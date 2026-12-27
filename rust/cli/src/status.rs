//! `status-linha` e `modo`.

use crate::armazem::ler_json;
use crate::caminhos::{maquina, rotulo_maquina, Caminhos};
use roteador_nucleo::config::fontes_catalogo;
use roteador_nucleo::json::campo;
use roteador_nucleo::politica::nivel_do_modelo;
use serde_json::Value;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// `sombra`: decide e registra como o `on`, sem mostrar nada ao Claude.
pub const MODOS: [&str; 4] = ["on", "skills", "sombra", "off"];

fn sid_valido(sid: &str) -> bool {
    let mut chars = sid.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphanumeric())
        && sid.len() <= 128
        && sid
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn ler_texto(caminho: &Path) -> Option<String> {
    fs::read_to_string(caminho)
        .ok()
        .map(|t| t.trim_end_matches('\n').to_string())
}

/// Linha da sessão (ou o `status.txt` global) e, embaixo, a da continuidade.
pub fn status_linha(c: &Caminhos, entrada: &Value) -> String {
    let sid = match campo(entrada, "session_id") {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        outro => outro.to_string(),
    };
    let status_sessao = if sid_valido(&sid) {
        ler_json(&c.estado.join("sessoes").join(format!("{sid}.json"))).and_then(|s| {
            s.get("status")
                .and_then(Value::as_str)
                .filter(|x| !x.is_empty())
                .map(str::to_string)
        })
    } else {
        None
    };
    let linha = match status_sessao {
        Some(s) => format!("{}{s}", rotulo_maquina()),
        None => {
            ler_texto(&c.estado.join("status.txt")).unwrap_or_else(|| "roteador: sem status".into())
        }
    };
    match ler_texto(&c.continuidade.join("status.txt")).filter(|e| !e.is_empty()) {
        Some(extra) => format!("{linha}\n{extra}"),
        None => linha,
    }
}

/// Modo gravado, senão `modo_padrao`.
pub fn ler_modo(c: &Caminhos, config: &Value) -> String {
    let padrao = config
        .get("modo_padrao")
        .and_then(Value::as_str)
        .unwrap_or("skills")
        .to_string();
    match fs::read_to_string(c.estado.join("modo")) {
        Ok(t) => {
            let m = t.trim().to_string();
            if MODOS.contains(&m.as_str()) {
                m
            } else {
                padrao
            }
        }
        Err(_) => padrao,
    }
}

fn duas_casas(v: &Value) -> Option<String> {
    // Só decimal ganha casas; inteiro do JSON fica como está.
    v.as_number()
        .filter(|n| n.is_f64())
        .and_then(|n| n.as_f64())
        .map(|x| format!(" {x:.2}"))
}

/// Texto da linha de status.
pub fn texto_status(config: &Value, raiz: &Path, decisao: Option<&Value>, modo: &str) -> String {
    let texto = texto_da_decisao(config, raiz, decisao, modo);
    if modo == "sombra" && decisao.is_some() {
        return texto.replacen("roteador:", "roteador (sombra):", 1);
    }
    texto
}

fn texto_da_decisao(config: &Value, raiz: &Path, decisao: Option<&Value>, modo: &str) -> String {
    let copia_claude = raiz.join(".claude").join("skills").exists()
        && campo(campo(config, "catalogo"), "descoberta").as_bool() == Some(false)
        && !fontes_catalogo(config).iter().any(|f| f == "claude");
    let aviso = if copia_claude || raiz.join(".agents").join("skills").exists() {
        "⚠ skills duplicadas · "
    } else {
        ""
    };
    if modo == "off" {
        return format!("{aviso}roteador: off");
    }
    let Some(d) = decisao else {
        return format!("{aviso}roteador: {modo}");
    };
    if campo(d, "falha").as_str() == Some("chave_ausente") {
        return format!("{aviso}roteador: sem chave");
    }
    let skill = campo(d, "skill").as_str().filter(|s| !s.is_empty());
    let chance = if skill.is_some() {
        duas_casas(campo(d, "skill_chance")).unwrap_or_default()
    } else {
        String::new()
    };
    let parte_skill = format!("skill: {}{chance}", skill.unwrap_or("—"));
    let sufixo = match campo(d, "jev_ms") {
        Value::Number(n) if n.as_f64().is_some_and(|x| x != 0.0) => format!(" · {n}ms"),
        _ => String::new(),
    };
    // O rótulo é do modelo usado: com `modelo_minimo`, ele pode não ser o do nível.
    let rotulo_de = |nivel: &Value| -> String {
        let do_nivel = |n: &str| config.get("niveis").and_then(|x| x.get(n));
        let modelo = campo(d, "modelo");
        nivel
            .as_str()
            .filter(|n| {
                modelo.is_null() || do_nivel(n).is_some_and(|x| campo(x, "modelo") == modelo)
            })
            .or_else(|| nivel_do_modelo(config, modelo.as_str()))
            .or(nivel.as_str())
            .and_then(do_nivel)
            .and_then(|x| x.get("rotulo"))
            .and_then(Value::as_str)
            .unwrap_or("?")
            .to_string()
    };
    let texto = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Null => "nenhum".into(),
        outro => outro.to_string(),
    };
    match campo(d, "atalho").as_str() {
        Some("comando") => {
            return format!(
                "{aviso}roteador: comando /{} · {parte_skill}",
                texto(campo(d, "comando"))
            )
        }
        Some("direto") => return format!("{aviso}roteador: direto (>>)"),
        Some("continuidade") => {
            return format!(
                "{aviso}roteador: retomada [continuidade] → {} ({}) · {parte_skill}",
                texto(campo(d, "especialista")),
                rotulo_de(campo(d, "nivel_final"))
            )
        }
        _ => {}
    }
    if modo == "skills" {
        let prefixo = if roteador_nucleo::json::verdadeiro(campo(d, "falha")) {
            "seletor: jev indisponível"
        } else {
            "seletor"
        };
        return format!("{aviso}{prefixo} · {parte_skill}{sufixo}");
    }
    let nivel = match campo(d, "nivel_final") {
        Value::Null if d.get("nivel_final").is_none() => Value::String("?".into()),
        outro => outro.clone(),
    };
    let rotulo = rotulo_de(&nivel);
    if roteador_nucleo::json::verdadeiro(campo(d, "falha")) {
        return format!(
            "{aviso}roteador: jev indisponível → {} · {parte_skill}",
            rotulo.to_lowercase()
        );
    }
    let conf = duas_casas(campo(d, "nivel_confianca")).unwrap_or_default();
    let seta = match campo(d, "escalada") {
        v if roteador_nucleo::json::verdadeiro(v) => format!(" ↑{}", texto(v)),
        _ => String::new(),
    };
    if campo(d, "execucao_direta").as_bool() == Some(true) {
        return format!("{aviso}roteador: simples{conf} → nesta sessão · {parte_skill}{sufixo}");
    }
    let nome_nivel = if nivel.as_str() == Some("dificil") {
        "difícil".to_string()
    } else {
        texto(&nivel)
    };
    format!(
        "{aviso}roteador: {nome_nivel}{conf}{seta} → {} ({rotulo}) · {parte_skill}{sufixo}",
        texto(campo(d, "especialista"))
    )
}

/// Última decisão do log (sem sessão): mesma leitura de `ler_ultima_decisao()`.
fn ultima_decisao(c: &Caminhos) -> Option<Value> {
    let mut arquivo = fs::File::open(c.estado.join("decisoes.jsonl")).ok()?;
    let tamanho = arquivo.seek(SeekFrom::End(0)).ok()?;
    arquivo
        .seek(SeekFrom::Start(tamanho.saturating_sub(65_536)))
        .ok()?;
    let mut bytes = Vec::new();
    arquivo.read_to_end(&mut bytes).ok()?;
    let texto = String::from_utf8_lossy(&bytes);
    texto
        .trim()
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|d| campo(d, "atalho").as_str() != Some("retorno_interno"))
}

pub fn modo(c: &Caminhos, config: &Value, raiz: &Path, acao: &str) -> i32 {
    if MODOS.contains(&acao) {
        let gravou = fs::create_dir_all(&c.estado)
            .and_then(|_| fs::write(c.estado.join("modo"), format!("{acao}\n")));
        if let Err(e) = gravou {
            eprintln!("erro: {e}");
            return 1;
        }
        let status = texto_status(config, raiz, None, acao);
        let _ = fs::write(
            c.estado.join("status.txt"),
            format!("{}{status}\n", rotulo_maquina()),
        );
        println!("roteador: modo {acao}");
        if acao == "on" {
            println!(
                "Lembrete: ponha a sessão principal no modelo da configuração com /model {}.",
                crate::economia::modelo_coordenador(config)
            );
            crate::economia::ao_ligar(c, config);
        }
        return 0;
    }
    let atual = ler_modo(c, config);
    let ultima = ultima_decisao(c);
    println!("máquina: {}", maquina());
    println!("modo: {atual}");
    let nome = crate::segredos::nome_da_chave(config);
    let origem = crate::segredos::achar(nome, &crate::segredos::arquivos(c))
        .map(|(_, origem)| format!("presente ({origem})"));
    println!("chave {nome}: {}", origem.as_deref().unwrap_or("AUSENTE"));
    let texto = ultima
        .as_ref()
        .map(|u| texto_status(config, raiz, Some(u), &atual))
        .unwrap_or_else(|| "nenhuma".into());
    println!("última decisão: {texto}");
    println!("{}", crate::economia::linhas_status(c, config));
    0
}

#[cfg(test)]
mod testes {
    use super::*;
    use serde_json::json;

    #[test]
    fn rotulo_e_do_modelo_usado() {
        let config = json!({"niveis": {"simples": {"modelo": "a", "rotulo": "A"},
                                       "dificil": {"modelo": "c", "rotulo": "C"}}});
        let texto = |modelo: Value, atalho: Value| {
            let d = json!({"nivel_final": "simples", "modelo": modelo, "especialista": "revisor",
                           "atalho": atalho});
            texto_status(&config, Path::new("/nao-existe"), Some(&d), "on")
        };
        assert!(texto(json!("c"), Value::Null).contains("simples → revisor (C)"));
        assert!(texto(json!("c"), json!("continuidade")).contains("revisor (C)"));
        assert!(texto(json!("a"), Value::Null).contains("revisor (A)"));
        // Modelo que saiu da configuração: vale o do nível.
        assert!(texto(json!("x"), Value::Null).contains("revisor (A)"));
    }
}
