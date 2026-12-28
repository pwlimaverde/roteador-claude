//! Identidade de tarefa (`T-AAAAMMDD-NNNN`): índice, estados e subagentes.
//!
//! Arquivos (`indice.json` e `<T-id>.json` na pasta de
//! tarefas), trava (`indice.lock`, 3 s) e gravação atômica. O pedido e o título
//! passam por `mascarar`.

use crate::armazem::{gravar_json, ler_json, travar};
use crate::relogio::agora;
use roteador_nucleo::json::{campo, verdadeiro};
use roteador_nucleo::mascarar::mascarar;
use roteador_nucleo::tarefas::{estado_efetivo, pode_transicionar, titulo_de, valido, Estado};
use roteador_nucleo::tempo::{dia_compacto, escrever_iso, ler_iso};
use roteador_nucleo::texto::fatiar;
use serde_json::{json, Map, Value};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const FINAIS: [&str; 2] = ["concluida", "abandonada"];
const LIMITE_PEDIDO: usize = 2000;
const LIMITE_RESUMO_SUBAGENTE: usize = 500;
const HISTORICO_MAX: usize = 50;
const SUBAGENTES_MAX: usize = 20;

/// Erro de valor: transição inválida, ID ou estado desconhecido.
pub fn erro_valor(texto: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, texto)
}

fn arquivo(pasta: &Path, id: &str) -> Option<PathBuf> {
    valido(id).then(|| pasta.join(format!("{id}.json")))
}

/// A tarefa completa, ou `None` (ID inválido, sem arquivo ou ilegível).
pub fn ler(pasta: &Path, id: &str) -> Option<Value> {
    ler_json(&arquivo(pasta, id)?)
}

pub fn ler_indice(pasta: &Path) -> Map<String, Value> {
    let mut indice = ler_json(&pasta.join("indice.json"))
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    indice.entry("versao").or_insert(json!(1));
    indice.entry("contadores").or_insert(json!({}));
    indice.entry("tarefas").or_insert(json!({}));
    indice
}

fn gravar_indice(pasta: &Path, indice: &mut Map<String, Value>) -> io::Result<()> {
    // Contadores de dias antigos não servem mais; dois dias de folga para a virada do dia.
    let corte = dia_compacto(agora() - 2 * 86_400);
    if let Some(cont) = indice.get_mut("contadores").and_then(Value::as_object_mut) {
        cont.retain(|k, _| k.as_str() >= corte.as_str());
    }
    gravar_json(&pasta.join("indice.json"), &Value::Object(indice.clone()))
}

pub fn resumo(t: &Value) -> Value {
    json!({
        "titulo": campo(t, "titulo"),
        "estado": campo(t, "estado"),
        "sessao": campo(t, "sessao_origem"),
        "sessoes": campo(t, "sessoes").as_array().cloned().unwrap_or_default(),
        "especialista": campo(campo(t, "decisao"), "especialista"),
        "atualizada_em": campo(t, "atualizada_em"),
    })
}

fn gravar(pasta: &Path, indice: &mut Map<String, Value>, tarefa: &Value) -> io::Result<()> {
    let id = campo(tarefa, "id").as_str().unwrap_or_default().to_string();
    let caminho =
        arquivo(pasta, &id).ok_or_else(|| erro_valor(format!("id de tarefa inválido: '{id}'")))?;
    gravar_json(&caminho, tarefa)?;
    if !indice.get("tarefas").is_some_and(Value::is_object) {
        indice.insert("tarefas".into(), json!({}));
    }
    if let Some(t) = indice.get_mut("tarefas").and_then(Value::as_object_mut) {
        t.insert(id, resumo(tarefa));
    }
    Ok(())
}

/// Acrescenta um evento ao histórico (no máximo 50).
pub fn evento(tarefa: &mut Map<String, Value>, nome: &str, dados: &[(&str, Value)]) {
    let mut linha = Map::new();
    linha.insert("em".into(), json!(escrever_iso(agora())));
    linha.insert("evento".into(), json!(nome));
    for (k, v) in dados {
        linha.insert((*k).into(), v.clone());
    }
    if !tarefa.get("historico").is_some_and(Value::is_array) {
        tarefa.insert("historico".into(), json!([]));
    }
    if let Some(lista) = tarefa.get_mut("historico").and_then(Value::as_array_mut) {
        lista.push(Value::Object(linha));
        let excesso = lista.len().saturating_sub(HISTORICO_MAX);
        lista.drain(..excesso);
    }
}

fn travar_indice(pasta: &Path) -> io::Result<crate::armazem::Trava> {
    travar(&pasta.join("indice.lock"), Duration::from_secs(3))
}

/// Opções de `criar` usadas pela migração (`T-migr-<slug>`).
#[derive(Default)]
pub struct OpcoesCriar<'a> {
    pub tarefa_id: Option<&'a str>,
    pub estado: Option<&'a str>,
    pub execucao_slug: Option<&'a str>,
    /// Foto do repositório ao nascer (`roteador::foto_do_repositorio`).
    pub repositorio: Option<Value>,
}

/// Cria a tarefa com o próximo ID do dia (ou o ID dado, na migração).
pub fn criar(
    pasta: &Path,
    pedido: &str,
    sessao: Option<&str>,
    decisao: &Value,
    opcoes: OpcoesCriar<'_>,
) -> io::Result<Value> {
    let _trava = travar_indice(pasta)?;
    let momento = agora();
    let mut indice = ler_indice(pasta);
    let id = match opcoes.tarefa_id {
        None => {
            let dia = dia_compacto(momento);
            let contadores = indice
                .entry("contadores")
                .or_insert(json!({}))
                .as_object_mut()
                .ok_or_else(|| erro_valor("contadores inválidos".into()))?;
            let atual = match contadores.get(&dia) {
                Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
                Some(Value::String(s)) => s.trim().parse().unwrap_or(0),
                _ => 0,
            };
            let numero = atual + 1;
            contadores.insert(dia.clone(), json!(numero));
            format!("T-{dia}-{numero:04}")
        }
        Some(id) if valido(id) => id.to_string(),
        Some(id) => return Err(erro_valor(format!("id de tarefa inválido: '{id}'"))),
    };
    let mascarado = mascarar(pedido);
    let pedido_mascarado = fatiar(&mascarado, LIMITE_PEDIDO);
    let decisao = if decisao.is_object() {
        decisao.clone()
    } else {
        json!({})
    };
    let mut tarefa = Map::new();
    tarefa.insert("id".into(), json!(id));
    tarefa.insert("titulo".into(), json!(titulo_de(pedido_mascarado)));
    tarefa.insert("pedido".into(), json!(pedido_mascarado));
    tarefa.insert(
        "estado".into(),
        json!(opcoes.estado.unwrap_or("em_andamento")),
    );
    tarefa.insert("criada_em".into(), json!(escrever_iso(momento)));
    tarefa.insert("atualizada_em".into(), json!(escrever_iso(momento)));
    tarefa.insert("sessao_origem".into(), json!(sessao));
    tarefa.insert(
        "sessoes".into(),
        json!(sessao.map(|s| vec![s]).unwrap_or_default()),
    );
    tarefa.insert("decisao".into(), decisao);
    tarefa.insert("subagentes".into(), json!([]));
    tarefa.insert("execucao_slug".into(), json!(opcoes.execucao_slug));
    if let Some(r) = opcoes.repositorio {
        tarefa.insert("repositorio".into(), r);
    }
    tarefa.insert("historico".into(), json!([]));
    evento(&mut tarefa, "criada", &[]);
    let tarefa = Value::Object(tarefa);
    gravar(pasta, &mut indice, &tarefa)?;
    gravar_indice(pasta, &mut indice)?;
    Ok(tarefa)
}

/// Lê a tarefa, aplica `mudar` e grava (índice junto), sob a trava. `Ok(None)` sem a tarefa.
pub fn atualizar<F>(pasta: &Path, id: &str, mudar: F) -> io::Result<Option<Value>>
where
    F: FnOnce(&mut Map<String, Value>) -> io::Result<()>,
{
    let _trava = travar_indice(pasta)?;
    let mut indice = ler_indice(pasta);
    let Some(Value::Object(mut tarefa)) = ler(pasta, id) else {
        return Ok(None);
    };
    mudar(&mut tarefa)?;
    tarefa.insert("atualizada_em".into(), json!(escrever_iso(agora())));
    let tarefa = Value::Object(tarefa);
    gravar(pasta, &mut indice, &tarefa)?;
    gravar_indice(pasta, &mut indice)?;
    Ok(Some(tarefa))
}

/// Muda o estado; erro de valor se o estado não existe ou a transição não vale.
pub fn transicionar(
    pasta: &Path,
    id: &str,
    estado: &str,
    nome_evento: Option<&str>,
) -> io::Result<Option<Value>> {
    let destino = Estado::de_nome(estado)
        .ok_or_else(|| erro_valor(format!("estado de tarefa desconhecido: {estado}")))?;
    atualizar(pasta, id, |t| {
        let de = t.get("estado").cloned().unwrap_or(Value::Null);
        if !pode_transicionar(de.as_str(), destino) {
            return Err(erro_valor(format!(
                "transição inválida: {} → {estado}",
                texto_simples(&de)
            )));
        }
        if de.as_str() != Some(estado) {
            evento(t, nome_evento.unwrap_or(estado), &[("de", de)]);
        }
        t.insert("estado".into(), json!(estado));
        Ok(())
    })
}

/// Valor como texto, para a mensagem de erro.
fn texto_simples(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "nenhum".into(),
        outro => outro.to_string(),
    }
}

/// Mensagem do dono nesta tarefa: atividade, sessão, decisão mais recente e `em_andamento`.
pub fn tocar(
    pasta: &Path,
    id: &str,
    sessao: Option<&str>,
    decisao: Option<&Value>,
    nome_evento: &str,
) -> io::Result<Option<Value>> {
    atualizar(pasta, id, |t| {
        if let Some(s) = sessao.filter(|s| !s.is_empty()) {
            if !t.get("sessoes").is_some_and(Value::is_array) {
                t.insert("sessoes".into(), json!([]));
            }
            if let Some(lista) = t.get_mut("sessoes").and_then(Value::as_array_mut) {
                if !lista.iter().any(|x| x.as_str() == Some(s)) {
                    lista.push(json!(s));
                }
            }
        }
        if let Some(d) = decisao.filter(|d| verdadeiro(d)) {
            t.insert("decisao".into(), d.clone());
        }
        let de = t.get("estado").cloned().unwrap_or(Value::Null);
        if de.as_str() != Some("em_andamento") {
            let nome = if matches!(
                de.as_str(),
                Some("pausada_limite" | "aguardando_dono" | "aberta")
            ) {
                "retomada"
            } else {
                nome_evento
            };
            evento(t, nome, &[("de", de)]);
            t.insert("estado".into(), json!("em_andamento"));
        }
        Ok(())
    })
}

/// Resumos do índice (com `id` e o estado efetivo), do mais recente para o mais antigo.
pub fn listar(pasta: &Path, sessao: Option<&str>, incluir_finais: bool) -> Vec<Value> {
    let momento = agora();
    let indice = ler_indice(pasta);
    let mut itens: Vec<Value> = Vec::new();
    if let Some(tarefas) = indice.get("tarefas").and_then(Value::as_object) {
        for (id, resumo) in tarefas {
            let quando = campo(resumo, "atualizada_em").as_str().and_then(ler_iso);
            let estado = estado_efetivo(campo(resumo, "estado").as_str(), quando, momento);
            if !incluir_finais && FINAIS.contains(&estado.as_str()) {
                continue;
            }
            if let Some(s) = sessao.filter(|s| !s.is_empty()) {
                let tem = campo(resumo, "sessoes")
                    .as_array()
                    .is_some_and(|l| l.iter().any(|x| x.as_str() == Some(s)));
                if !tem {
                    continue;
                }
            }
            let mut item = resumo.as_object().cloned().unwrap_or_default();
            item.insert("id".into(), json!(id));
            item.insert("estado".into(), json!(estado));
            itens.push(Value::Object(item));
        }
    }
    // Estável, do mais recente ao mais antigo (empate mantém a ordem do índice).
    let chave = |v: &Value| match campo(v, "atualizada_em") {
        Value::String(s) => s.clone(),
        v if !verdadeiro(v) => String::new(),
        outro => outro.to_string(),
    };
    itens.sort_by_key(|b| std::cmp::Reverse(chave(b)));
    itens
}

/// Até 5 tarefas não finais da sessão, mais recentes primeiro.
pub fn abertas(pasta: &Path, sessao: &str) -> Vec<Value> {
    if sessao.is_empty() {
        return Vec::new();
    }
    let mut lista = listar(pasta, Some(sessao), false);
    lista.truncate(5);
    lista
}

/// `PostToolUse` do Agent/Task: o subagente passa a fazer parte da tarefa.
pub fn ligar_subagente(
    pasta: &Path,
    id: &str,
    agent_id: &Value,
    agent_type: &Value,
    modelo: &Value,
    tool_use_id: &Value,
    estado: &Value,
) -> io::Result<Option<Value>> {
    atualizar(pasta, id, |t| {
        if !t.get("subagentes").is_some_and(Value::is_array) {
            t.insert("subagentes".into(), json!([]));
        }
        let dados = json!({
            "agent_id": agent_id, "agent_type": agent_type, "tool_use_id": tool_use_id,
            "modelo": modelo, "estado": estado, "em": escrever_iso(agora()),
        });
        let mut novo = false;
        if let Some(lista) = t.get_mut("subagentes").and_then(Value::as_array_mut) {
            let existente = lista.iter_mut().find(|s| {
                (verdadeiro(agent_id) && campo(s, "agent_id") == agent_id)
                    || (verdadeiro(tool_use_id) && campo(s, "tool_use_id") == tool_use_id)
            });
            match existente.and_then(Value::as_object_mut) {
                Some(s) => {
                    // O `SubagentStop` pode chegar antes deste evento: parado não volta a rodar.
                    let parado = campo_de(s, "estado") == Some("completed");
                    for (k, v) in dados.as_object().into_iter().flatten() {
                        if !v.is_null() && !(parado && k == "estado") {
                            s.insert(k.clone(), v.clone());
                        }
                    }
                }
                None => {
                    lista.push(dados);
                    novo = true;
                }
            }
        }
        if novo {
            evento(t, "subagente_ligado", &[("agent_id", agent_id.clone())]);
        }
        if let Some(lista) = t.get_mut("subagentes").and_then(Value::as_array_mut) {
            let excesso = lista.len().saturating_sub(SUBAGENTES_MAX);
            lista.drain(..excesso);
        }
        Ok(())
    })
}

fn campo_de<'a>(m: &'a Map<String, Value>, chave: &str) -> Option<&'a str> {
    m.get(chave).and_then(Value::as_str)
}

/// O subagente entregou ou parou: estado `completed`, os primeiros 500 caracteres do relatório
/// e o caminho do texto integral. `false` se a tarefa não tem esse subagente.
pub fn parar_subagente(
    pasta: &Path,
    id: &str,
    agent_id: &str,
    resumo: &str,
    relatorio: Option<&str>,
) -> io::Result<bool> {
    let mut achou = false;
    atualizar(pasta, id, |t| {
        if let Some(lista) = t.get_mut("subagentes").and_then(Value::as_array_mut) {
            for s in lista.iter_mut() {
                if campo(s, "agent_id").as_str() == Some(agent_id) {
                    if let Some(m) = s.as_object_mut() {
                        m.insert("estado".into(), json!("completed"));
                        m.insert("parado_em".into(), json!(escrever_iso(agora())));
                        if !resumo.is_empty() {
                            let mascarado = mascarar(resumo);
                            m.insert(
                                "resumo".into(),
                                json!(fatiar(&mascarado, LIMITE_RESUMO_SUBAGENTE)),
                            );
                        }
                        if let Some(r) = relatorio {
                            m.insert("relatorio".into(), json!(r));
                        }
                    }
                    achou = true;
                }
            }
        }
        Ok(())
    })?;
    Ok(achou)
}

/// Tarefa da sessão que tem este subagente (as 20 mais recentes, finais incluídas).
pub fn tarefa_do_subagente(pasta: &Path, agent_id: &str, sessao: Option<&str>) -> Option<String> {
    listar(pasta, sessao, true)
        .iter()
        .take(20)
        .filter_map(|r| campo(r, "id").as_str())
        .find(|id| {
            ler(pasta, id).is_some_and(|t| {
                campo(&t, "subagentes").as_array().is_some_and(|l| {
                    l.iter()
                        .any(|s| campo(s, "agent_id").as_str() == Some(agent_id))
                })
            })
        })
        .map(str::to_string)
}

/// O que a retenção faz com uma tarefa.
pub enum Destino {
    Manter,
    /// `concluida`: o trabalho acabou sem relatório.
    Concluir,
    /// `abandonada`: sai da lista, mas dá para retomar.
    Abandonar,
    Apagar,
}

/// Aplica a retenção às tarefas do índice, sob a trava (sem espera). Os contadores ficam. Uma
/// tarefa que não dá para gravar ou apagar fica para a próxima vez, sem deter as outras: o índice
/// precisa ser gravado com o que já mudou.
pub fn limpar(pasta: &Path, decidir: impl Fn(&str, &Value) -> Destino) -> io::Result<()> {
    if !pasta.join("indice.json").is_file() {
        return Ok(());
    }
    let _trava = travar(&pasta.join("indice.lock"), Duration::ZERO)?;
    let mut indice = ler_indice(pasta);
    let ids: Vec<String> = indice
        .get("tarefas")
        .and_then(Value::as_object)
        .map(|t| t.keys().filter(|id| valido(id)).cloned().collect())
        .unwrap_or_default();
    let mut mudou = false;
    for id in ids {
        let (Some(arq), Some(mut tarefa)) = (arquivo(pasta, &id), ler(pasta, &id)) else {
            continue;
        };
        if !std::fs::symlink_metadata(&arq).is_ok_and(|m| m.is_file()) {
            continue;
        }
        match decidir(&id, &tarefa) {
            Destino::Manter => continue,
            destino @ (Destino::Concluir | Destino::Abandonar) => {
                let (estado, motivo) = match destino {
                    Destino::Concluir => ("concluida", "trabalho_terminado"),
                    _ => ("abandonada", "sem_atividade"),
                };
                if let Some(t) = tarefa.as_object_mut() {
                    let de = t.get("estado").cloned().unwrap_or(Value::Null);
                    evento(t, estado, &[("de", de), ("motivo", json!(motivo))]);
                    t.insert("estado".into(), json!(estado));
                    // O prazo para apagar conta daqui.
                    t.insert("atualizada_em".into(), json!(escrever_iso(agora())));
                }
                if gravar(pasta, &mut indice, &tarefa).is_err() {
                    continue;
                }
            }
            Destino::Apagar => {
                if std::fs::remove_file(&arq).is_err() {
                    continue;
                }
                if let Some(t) = indice.get_mut("tarefas").and_then(Value::as_object_mut) {
                    t.shift_remove(&id);
                }
            }
        }
        mudou = true;
    }
    if mudou {
        gravar_indice(pasta, &mut indice)?;
    }
    Ok(())
}

/// Marca que o relatório já foi pedido; `false` se já estava marcado ou se não deu para gravar.
pub fn marcar_lembrete(pasta: &Path, id: &str) -> bool {
    const CHAVE: &str = "relatorio_pedido_em";
    let mut marcou = false;
    let gravou = atualizar(pasta, id, |t| {
        if t.get(CHAVE).is_none_or(Value::is_null) {
            t.insert(CHAVE.into(), json!(escrever_iso(agora())));
            marcou = true;
        }
        Ok(())
    });
    marcou && matches!(gravou, Ok(Some(_)))
}

/// A tarefa ganha `execucao_slug`.
pub fn definir_execucao(pasta: &Path, id: &str, slug: &str) -> io::Result<Option<Value>> {
    atualizar(pasta, id, |t| {
        t.insert("execucao_slug".into(), json!(slug));
        Ok(())
    })
}
