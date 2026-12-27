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

/// Saída do gancho; `true` quando a chamada foi devolvida e o subagente não vai abrir.
pub fn antes(c: &Caminhos, config: &Value, entrada: &Value) -> (Option<Value>, bool) {
    let pedido = campo(entrada, "tool_input");
    let sid = campo(entrada, "session_id").as_str();
    let principal = campo(entrada, "agent_id").as_str().unwrap_or("").is_empty();
    if !principal
        || !pedido.is_object()
        || !matches!(campo(entrada, "tool_name").as_str(), Some("Agent" | "Task"))
        || ler_modo(c, config) != "on"
    {
        return (None, false);
    }
    let ajustes = campo(config, "subagentes");
    let ligado = |chave: &str| campo(ajustes, chave).as_bool().unwrap_or(true);
    let sessao = ler_sessao(c, sid).unwrap_or(Value::Null);
    let decisao = campo(&sessao, "ultima_roteada");
    let tipo = campo(pedido, "subagent_type").as_str().unwrap_or("");

    let tarefa = campo(&sessao, "tarefa_corrente").as_str().unwrap_or("");
    let trabalho = matches!(
        campo(decisao, "nivel_final").as_str(),
        Some("rotina" | "medio" | "dificil")
    ) && !DE_LEITURA.contains(&tipo);
    if let Some(texto) = campo(pedido, "prompt").as_str() {
        let faltam = faltas(texto);
        if ligado("conferir_pedido")
            && trabalho
            && !tarefa.is_empty()
            && !faltam.is_empty()
            && campo(&sessao, "pedido_devolvido").as_str() != Some(tarefa)
        {
            // Só devolve se a marca foi gravada: sem ela, devolveria para sempre.
            atualizar_sessao(c, sid, |s| {
                s.insert("pedido_devolvido".into(), json!(tarefa));
            });
            let marcada = ler_sessao(c, sid)
                .is_some_and(|s| campo(&s, "pedido_devolvido").as_str() == Some(tarefa));
            if marcada {
                let motivo = format!(
                    "[roteador] O pedido ao subagente não diz {}. Complete e chame de novo; esta \
                     conferência acontece uma vez por tarefa.",
                    faltam.join(", nem ")
                );
                let saida = json!({"hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": motivo,
                }});
                return (Some(saida), true);
            }
        }
    }

    let mut esp = json!({"hookEventName": "PreToolUse"});
    // Modelo ou agente escolhido por quem chamou prevalece: a definição de outro agente tem o seu.
    let decidido = tipo.is_empty()
        || tipo == "general-purpose"
        || campo(decisao, "especialista").as_str() == Some(tipo);
    // No modo automático do Claude Code, uma entrada alterada pode ser negada.
    let automatico = campo(entrada, "permission_mode").as_str() == Some("auto");
    let livre = campo(pedido, "model").as_str().unwrap_or("").is_empty();
    if ligado("fixar_modelo") && decidido && livre && !automatico {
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
    let limite = campo(ajustes, "avisar_apos")
        .as_u64()
        .unwrap_or(AVISAR_APOS);
    if limite > 0 && total > 0 && total % limite == 0 {
        esp["additionalContext"] = json!(format!(
            "[roteador] Esta sessão já abriu {total} subagentes. Continue os que existem com \
             SendMessage, ou resolva aqui o que for pequeno, antes de abrir outro."
        ));
    }
    let util = esp.as_object().is_some_and(|m| m.len() > 1);
    (util.then(|| json!({ "hookSpecificOutput": esp })), false)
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
