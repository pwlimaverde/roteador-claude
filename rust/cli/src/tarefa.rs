//! `roteador tarefa listar|mostrar|fechar`: mesmos arquivos e mesma saída de
//! `roteador.py --cli tarefas` (índice `indice.json`, tarefa `<T-id>.json`, trava `indice.lock`).

use crate::armazem::{gravar_json, ler_json, texto_json, travar};
use crate::caminhos::Caminhos;
use roteador_nucleo::json::campo;
use roteador_nucleo::tarefas::{estado_efetivo, pode_transicionar, valido, Estado};
use roteador_nucleo::tempo::{dia_compacto, escrever_iso, ler_iso};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const FINAIS: [&str; 2] = ["concluida", "abandonada"];
const HISTORICO_MAX: usize = 50;

pub fn agora() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn arquivo(pasta: &Path, id: &str) -> Option<PathBuf> {
    valido(id).then(|| pasta.join(format!("{id}.json")))
}

fn ler(pasta: &Path, id: &str) -> Option<Value> {
    ler_json(&arquivo(pasta, id)?)
}

fn ler_indice(pasta: &Path) -> Map<String, Value> {
    let mut indice = ler_json(&pasta.join("indice.json"))
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    indice.entry("versao").or_insert(json!(1));
    indice.entry("contadores").or_insert(json!({}));
    indice.entry("tarefas").or_insert(json!({}));
    indice
}

/// Uma linha da lista: id, estado, especialista, há quanto tempo e título.
fn linha(id: &str, resumo: &Value, estado: &str, momento: i64) -> String {
    let idade = match campo(resumo, "atualizada_em").as_str().and_then(ler_iso) {
        Some(t) => {
            let minutos = (momento - t).div_euclid(60);
            if minutos < 60 {
                format!("{minutos} min")
            } else if minutos < 2880 {
                format!("{} h", minutos.div_euclid(60))
            } else {
                format!("{} d", minutos.div_euclid(1440))
            }
        }
        None => "?".into(),
    };
    let especialista = campo(resumo, "especialista")
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("—");
    let titulo = campo(resumo, "titulo").as_str().unwrap_or("");
    format!("{id} · {estado} · {especialista} · há {idade} · {titulo}")
}

pub fn listar(c: &Caminhos, todas: bool) -> i32 {
    let momento = agora();
    let indice = ler_indice(&c.tarefas);
    let mut itens: Vec<(String, Value, String)> = Vec::new();
    if let Some(tarefas) = indice.get("tarefas").and_then(Value::as_object) {
        for (id, resumo) in tarefas {
            let quando = campo(resumo, "atualizada_em").as_str().and_then(ler_iso);
            let estado = estado_efetivo(campo(resumo, "estado").as_str(), quando, momento);
            if !todas && FINAIS.contains(&estado.as_str()) {
                continue;
            }
            itens.push((id.clone(), resumo.clone(), estado));
        }
    }
    // Estável, do mais recente ao mais antigo (empate mantém a ordem do índice, como no Python).
    itens.sort_by(|a, b| {
        let chave = |v: &Value| match campo(v, "atualizada_em") {
            Value::String(s) => s.clone(),
            Value::Null => "".into(),
            outro => outro.to_string(),
        };
        chave(&b.1).cmp(&chave(&a.1))
    });
    if itens.is_empty() {
        println!("nenhuma tarefa aberta");
    } else {
        let linhas: Vec<String> = itens
            .iter()
            .map(|(id, r, e)| linha(id, r, e, momento))
            .collect();
        println!("{}", linhas.join("\n"));
    }
    0
}

pub fn mostrar(c: &Caminhos, id: &str) -> i32 {
    match ler(&c.tarefas, id) {
        Some(t) => {
            println!("{}", texto_json(&t, 2));
            0
        }
        None => {
            eprintln!("tarefa {id} não existe");
            1
        }
    }
}

fn resumo(t: &Value) -> Value {
    json!({
        "titulo": campo(t, "titulo"),
        "estado": campo(t, "estado"),
        "sessao": campo(t, "sessao_origem"),
        "sessoes": campo(t, "sessoes").as_array().cloned().unwrap_or_default(),
        "especialista": campo(campo(t, "decisao"), "especialista"),
        "atualizada_em": campo(t, "atualizada_em"),
    })
}

pub fn fechar(c: &Caminhos, id: &str, abandonar: bool) -> i32 {
    if ler(&c.tarefas, id).is_none() {
        eprintln!("tarefa {id} não existe");
        return 1;
    }
    let destino = if abandonar {
        Estado::Abandonada
    } else {
        Estado::Concluida
    };
    let resultado = (|| -> Result<(), String> {
        let _trava = travar(&c.tarefas.join("indice.lock"), Duration::from_secs(3))
            .map_err(|e| e.to_string())?;
        let mut indice = ler_indice(&c.tarefas);
        let Some(mut tarefa) = ler(&c.tarefas, id) else {
            return Ok(());
        };
        let momento = agora();
        let de = campo(&tarefa, "estado").clone();
        let de_estado = de.as_str().and_then(Estado::de_nome);
        if !pode_transicionar(de_estado, destino) {
            return Err(format!(
                "transição inválida: {} → {}",
                de.as_str().unwrap_or("?"),
                destino.nome()
            ));
        }
        if let Some(obj) = tarefa.as_object_mut() {
            if de.as_str() != Some(destino.nome()) {
                let historico = obj.entry("historico").or_insert(json!([]));
                if let Some(lista) = historico.as_array_mut() {
                    lista.push(json!({"em": escrever_iso(momento), "evento": format!("fechada_{}", destino.nome()),
                                      "de": de}));
                    let excesso = lista.len().saturating_sub(HISTORICO_MAX);
                    lista.drain(..excesso);
                }
            }
            obj.insert("estado".into(), json!(destino.nome()));
            obj.insert("atualizada_em".into(), json!(escrever_iso(momento)));
        }
        let caminho = arquivo(&c.tarefas, id).ok_or("id inválido")?;
        gravar_json(&caminho, &tarefa).map_err(|e| e.to_string())?;
        if let Some(t) = indice.get_mut("tarefas").and_then(Value::as_object_mut) {
            t.insert(id.to_string(), resumo(&tarefa));
        }
        // Contadores de mais de 2 dias não servem mais (mesma poda do Python).
        let corte = dia_compacto(momento - 2 * 86_400);
        if let Some(cont) = indice.get_mut("contadores").and_then(Value::as_object_mut) {
            cont.retain(|k, _| k.as_str() >= corte.as_str());
        }
        gravar_json(&c.tarefas.join("indice.json"), &Value::Object(indice))
            .map_err(|e| e.to_string())
    })();
    if let Err(erro) = resultado {
        eprintln!("erro: {erro}");
        return 1;
    }
    mostrar(c, id)
}
