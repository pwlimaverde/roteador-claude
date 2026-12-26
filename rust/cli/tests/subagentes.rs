//! Relatório do subagente preservado em qualquer ordem de eventos.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod apoio;

use apoio::Projeto;
use serde_json::{json, Value};
use std::fs;

const ID: &str = "a1b2";

fn projeto() -> Projeto {
    let p = Projeto::novo();
    p.responder(json!({
        "nivel": {"choice": "rotina", "confidence": 0.99},
        "especialista": {"choice": "general-purpose", "confidence": 0.9},
        "risco": {"noul": 0.0}}));
    p.mensagem("cria o endpoint de exportação de pedidos");
    p
}

fn pre(p: &Projeto) {
    p.evento(
        "PreToolUse",
        json!({"tool_name": "Agent", "tool_use_id": "u1",
            "tool_input": {"subagent_type": "general-purpose", "model": "sonnet"}}),
    );
}
fn post(p: &Projeto, id: &str) {
    p.evento(
        "PostToolUse",
        json!({"tool_name": "Agent", "tool_use_id": "u1",
            "tool_input": {"subagent_type": "general-purpose", "model": "sonnet"},
            "tool_response": {"agentId": id, "status": "async_launched"}}),
    );
}
fn parar(p: &Projeto, id: &str, texto: &str) {
    p.evento(
        "SubagentStop",
        json!({"agent_id": id, "last_assistant_message": texto}),
    );
}
fn entregar(p: &Projeto, id: &str, texto: &str) {
    p.evento(
        "PostToolUse",
        json!({"tool_name": "SubagentHandback", "agent_id": id, "tool_use_id": "u9",
            "tool_input": {"message": texto}}),
    );
}
fn subagentes(p: &Projeto) -> Vec<Value> {
    let t = p.json(&format!("tarefas/{}.json", p.tarefa()));
    t["subagentes"].as_array().unwrap().clone()
}
fn bruto(p: &Projeto, id: &str) -> String {
    fs::read_to_string(p.estado().join(format!("relatorios/brutos/{id}.md"))).unwrap()
}

#[test]
fn o_resumo_chega_a_tarefa_em_qualquer_ordem() {
    type Passo = fn(&Projeto);
    let pre: Passo = pre;
    let post: Passo = |p| post(p, ID);
    let parada: Passo = |p| parar(p, ID, "texto final");
    let entrega: Passo = |p| entregar(p, ID, "relatório da entrega");
    let ordens: [(&[Passo], &str); 5] = [
        (&[pre, parada, post], "texto final"),
        (&[pre, post, parada], "texto final"),
        (&[pre, entrega, parada, post], "relatório da entrega"),
        (&[pre, post, entrega, parada], "relatório da entrega"),
        (&[pre, post, parada, entrega], "relatório da entrega"),
    ];
    for (i, (ordem, esperado)) in ordens.iter().enumerate() {
        let p = projeto();
        for passo in *ordem {
            passo(&p);
        }
        let s = subagentes(&p);
        assert_eq!(s.len(), 1, "ordem {i}: {s:?}");
        assert_eq!(s[0]["estado"], "completed", "ordem {i}");
        assert_eq!(s[0]["resumo"], *esperado, "ordem {i}");
        let caminho = s[0]["relatorio"].as_str().unwrap();
        let lido = fs::read_to_string(p.raiz().join(caminho)).unwrap();
        assert!(lido.contains(esperado), "ordem {i}: {lido}");
    }
}

#[test]
fn guarda_o_texto_inteiro_mascarado_e_privado() {
    let p = projeto();
    pre(&p);
    post(&p, ID);
    let longo = format!(
        "{} --password hunter2fake fim-do-texto",
        "linha\n".repeat(400)
    );
    entregar(&p, ID, &longo);
    let texto = bruto(&p, ID);
    assert!(texto.contains("fim-do-texto") && !texto.contains("hunter2fake"));
    assert_eq!(subagentes(&p)[0]["resumo"].as_str().unwrap().len(), 500);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let arq = p.estado().join("relatorios/brutos/a1b2.md");
        assert_eq!(
            fs::metadata(arq).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn id_que_nao_serve_de_nome_e_recusado() {
    let p = projeto();
    for id in ["../fora", "a/b", "", "a.b", &"x".repeat(129)] {
        entregar(&p, id, "texto");
        parar(&p, id, "texto");
    }
    assert!(!p.estado().join("relatorios").exists());
    assert!(!p.estado().join("fora.md").exists());
}

#[test]
fn sem_tarefa_guarda_o_texto_e_nao_cria_tarefa() {
    let p = Projeto::novo();
    entregar(&p, ID, "relatório solto");
    parar(&p, ID, "tchau");
    assert!(bruto(&p, ID).contains("relatório solto"));
    assert!(!p.estado().join("tarefas").exists());
}
