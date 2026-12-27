//! Antes de abrir um subagente (`PreToolUse` de `Agent`): confere o pedido, garante o modelo
//! decidido e conta os subagentes da sessão.
//!
//! Só age no modo `on`, em chamadas da sessão principal. Ajustes em `subagentes`, na configuração.

use crate::caminhos::Caminhos;
use crate::roteador::{atualizar_sessao, ler_modo, ler_sessao};
use regex::Regex;
use roteador_nucleo::json::campo;
use roteador_nucleo::politica;
use serde_json::{json, Value};

const AVISAR_APOS: u64 = 12;
/// Agentes de leitura do próprio Claude Code: o pedido é uma pergunta, não um trabalho.
const DE_LEITURA: [&str; 4] = ["Explore", "Plan", "claude-code-guide", "statusline-setup"];

fn tem(texto: &str, padrao: &str) -> bool {
    Regex::new(padrao).is_ok_and(|r| r.is_match(texto))
}

/// O que o pedido não diz. Por palavras: na dúvida, considera que diz.
fn faltas(pedido: &str) -> Vec<&'static str> {
    let mut f = Vec::new();
    if !tem(
        pedido,
        r"(?i)[\w-]+/[\w.-]+|\b[\w-]+\.[a-z]{1,5}\b|\b(?:arquivos?|pastas?|diret[óo]rios?|files?|worktree|branch)\b",
    ) {
        f.push("os arquivos ou a pasta");
    }
    if !tem(
        pedido,
        r"(?i)\b(?:pront[oa]|conclu\w+|crit[ée]rios?|aceite|objetivo|resultado|entreg\w+|devolv\w+|respond\w+|relat[óo]rio|done|return|report|deliver\w*)\b",
    ) {
        f.push("o critério de pronto");
    }
    if !tem(
        pedido,
        r"(?i)\b(?:test\w*|verifi\w+|valid\w+|confir\w+|confer\w+|lint|clippy|analyze|check|prov[ae]s?|comprov\w+)\b",
    ) {
        f.push("como verificar");
    }
    f
}

/// Sinônimo aceito no parâmetro `model`.
fn sinonimo(modelo: &str) -> Option<&'static str> {
    politica::FAMILIAS.into_iter().find(|m| modelo.contains(m))
}

/// Chamada de `Agent` da conversa principal, no modo `on`: o pedido e o ID da sessão.
fn chamada<'a>(c: &Caminhos, config: &Value, entrada: &'a Value) -> Option<(&'a Value, &'a Value)> {
    let pedido = campo(entrada, "tool_input");
    let principal = campo(entrada, "agent_id").as_str().unwrap_or("").is_empty();
    let vale = principal
        && pedido.is_object()
        && matches!(campo(entrada, "tool_name").as_str(), Some("Agent" | "Task"))
        && ler_modo(c, config) == "on";
    vale.then(|| (pedido, campo(entrada, "session_id")))
}

fn ligado(config: &Value, chave: &str) -> bool {
    campo(campo(config, "subagentes"), chave)
        .as_bool()
        .unwrap_or(true)
}

/// Devolve o pedido incompleto, uma vez por tarefa. Com saída, o subagente não vai abrir.
pub fn devolver(c: &Caminhos, config: &Value, entrada: &Value) -> Option<Value> {
    let (pedido, sid) = chamada(c, config, entrada)?;
    let sid = sid.as_str();
    let sessao = ler_sessao(c, sid).unwrap_or(Value::Null);
    let tipo = campo(pedido, "subagent_type").as_str().unwrap_or("");
    let tarefa = campo(&sessao, "tarefa_corrente").as_str().unwrap_or("");
    let trabalho = matches!(
        campo(campo(&sessao, "ultima_roteada"), "nivel_final").as_str(),
        Some("rotina" | "medio" | "dificil")
    ) && !DE_LEITURA.contains(&tipo);
    let faltam = faltas(campo(pedido, "prompt").as_str()?);
    let ja_devolvido = |s: &Value| campo(s, "pedido_devolvido").as_str() == Some(tarefa);
    if !ligado(config, "conferir_pedido")
        || !trabalho
        || tarefa.is_empty()
        || faltam.is_empty()
        || ja_devolvido(&sessao)
    {
        return None;
    }
    // Só devolve se a marca foi gravada: sem ela, devolveria para sempre.
    atualizar_sessao(c, sid, |s| {
        s.insert("pedido_devolvido".into(), json!(tarefa));
    });
    ler_sessao(c, sid).filter(ja_devolvido)?;
    let motivo = format!(
        "[roteador] O pedido ao subagente não diz {}. Complete e chame de novo; esta \
         conferência acontece uma vez por tarefa.",
        faltam.join(", nem ")
    );
    Some(json!({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": motivo,
    }}))
}

/// O subagente vai abrir: fixa o modelo, conta a chamada e avisa quando já são muitas.
pub fn antes(c: &Caminhos, config: &Value, entrada: &Value) -> Option<Value> {
    let (pedido, sid) = chamada(c, config, entrada)?;
    let sid = sid.as_str();
    let sessao = ler_sessao(c, sid).unwrap_or(Value::Null);
    let decisao = campo(&sessao, "ultima_roteada");
    let tipo = campo(pedido, "subagent_type").as_str().unwrap_or("");
    let mut esp = json!({"hookEventName": "PreToolUse"});
    // Modelo ou agente escolhido por quem chamou prevalece: a definição de outro agente tem o seu.
    let decidido = tipo.is_empty()
        || tipo == "general-purpose"
        || campo(decisao, "especialista").as_str() == Some(tipo);
    // No modo automático do Claude Code, uma entrada alterada pode ser negada.
    let automatico = campo(entrada, "permission_mode").as_str() == Some("auto");
    let livre = campo(pedido, "model").as_str().unwrap_or("").is_empty();
    if ligado(config, "fixar_modelo") && decidido && livre && !automatico {
        if let Some(m) = campo(decisao, "modelo").as_str().and_then(sinonimo) {
            let mut novo = pedido.clone();
            novo["model"] = json!(m);
            esp["updatedInput"] = novo;
        }
    }

    let mut total = 0;
    atualizar_sessao(c, sid, |s| {
        total = s.get("subagentes").and_then(Value::as_u64).unwrap_or(0) + 1;
        s.insert("subagentes".into(), json!(total));
    });
    let limite = campo(campo(config, "subagentes"), "avisar_apos")
        .as_u64()
        .unwrap_or(AVISAR_APOS);
    if limite > 0 && total > 0 && total % limite == 0 {
        esp["additionalContext"] = json!(format!(
            "[roteador] Esta sessão já abriu {total} subagentes. Continue os que existem com \
             SendMessage, ou resolva aqui o que for pequeno, antes de abrir outro."
        ));
    }
    let util = esp.as_object().is_some_and(|m| m.len() > 1);
    util.then(|| json!({ "hookSpecificOutput": esp }))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn pedido_completo_nao_tem_faltas() {
        assert!(faltas("Corrija src/a.rs. Pronto quando `cargo test` passar.").is_empty());
        assert_eq!(
            faltas("arrume o login"),
            [
                "os arquivos ou a pasta",
                "o critério de pronto",
                "como verificar"
            ]
        );
        assert_eq!(faltas("Edite a.py e devolva o resumo"), ["como verificar"]);
    }
}
