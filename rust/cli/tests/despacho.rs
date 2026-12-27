//! Conferência, modelo e contagem antes de abrir um subagente.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod apoio;

use apoio::Projeto;
use serde_json::{json, Value};

const COMPLETO: &str = "Edite src/a.rs. Pronto quando os testes passarem.";

fn projeto() -> Projeto {
    let p = Projeto::novo();
    p.responder(json!({
        "nivel": {"choice": "rotina", "confidence": 0.99},
        "especialista": {"choice": "general-purpose", "confidence": 0.9},
        "risco": {"noul": 0.0}}));
    p.mensagem("cria o endpoint de exportação de pedidos");
    p
}

fn abrir(p: &Projeto, entrada: Value, mais: Value) -> Value {
    let mut dados = json!({"tool_name": "Agent", "tool_use_id": "u1", "tool_input": entrada});
    for (k, v) in mais.as_object().unwrap() {
        dados[k] = v.clone();
    }
    p.evento("PreToolUse", dados)["hookSpecificOutput"].clone()
}

#[test]
fn pedido_incompleto_volta_uma_vez_por_tarefa() {
    let p = projeto();
    let r = abrir(&p, json!({"prompt": "arrume o endpoint"}), json!({}));
    assert_eq!(r["permissionDecision"], "deny");
    let motivo = r["permissionDecisionReason"].as_str().unwrap();
    assert!(motivo.contains("como verificar"), "{motivo}");
    // O subagente devolvido não entra na tarefa nem na conta.
    let t = p.json(&format!("tarefas/{}.json", p.tarefa()));
    assert!(t["subagentes"].as_array().is_none_or(Vec::is_empty));
    let r = abrir(&p, json!({"prompt": "arrume o endpoint"}), json!({}));
    assert!(r["permissionDecision"].is_null(), "{r}");
    assert_eq!(p.json("sessoes/s1.json")["subagentes"], 1);
}

#[test]
fn modelo_decidido_entra_so_quando_ninguem_escolheu() {
    let p = projeto();
    let r = abrir(
        &p,
        json!({"prompt": COMPLETO, "description": "x"}),
        json!({}),
    );
    let decidido = p.json("sessoes/s1.json")["ultima_roteada"]["modelo"].clone();
    assert_eq!(r["updatedInput"]["model"], decidido);
    // A entrada é trocada inteira: o resto precisa vir junto.
    assert_eq!(r["updatedInput"]["prompt"], COMPLETO);
    assert_eq!(r["updatedInput"]["description"], "x");
    for (entrada, mais) in [
        (json!({"prompt": COMPLETO, "model": "opus"}), json!({})),
        (
            json!({"prompt": COMPLETO, "subagent_type": "Explore"}),
            json!({}),
        ),
        (
            json!({"prompt": COMPLETO}),
            json!({"permission_mode": "auto"}),
        ),
        (json!({"prompt": COMPLETO}), json!({"agent_id": "a1"})),
    ] {
        let r = abrir(&p, entrada, mais);
        assert!(r["updatedInput"].is_null(), "{r}");
    }
}

#[test]
fn avisa_a_cada_limite_de_subagentes() {
    let p = projeto();
    p.config(|c| c["subagentes"] = json!({"avisar_apos": 2, "fixar_modelo": false}));
    let avisos: Vec<bool> = (0..4)
        .map(|_| !abrir(&p, json!({"prompt": COMPLETO}), json!({}))["additionalContext"].is_null())
        .collect();
    assert_eq!(avisos, [false, true, false, true]);
}

#[test]
fn fora_do_modo_on_nao_mexe() {
    let p = projeto();
    p.rodar(&["modo", "skills"], "");
    assert!(abrir(&p, json!({"prompt": "arrume"}), json!({})).is_null());
}
