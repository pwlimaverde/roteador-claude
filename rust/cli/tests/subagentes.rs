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

/// Continuado com SendMessage, o mesmo subagente termina de novo: vale o texto da última execução.
#[test]
fn continuacao_substitui_a_entrega_anterior() {
    let p = projeto();
    pre(&p);
    post(&p, ID);
    entregar(&p, ID, "primeira entrega");
    parar(&p, ID, "");
    // Outra parada da mesma execução (um gancho pediu para seguir) não vale como continuação.
    p.evento(
        "SubagentStop",
        json!({"agent_id": ID, "last_assistant_message": "tchau", "stop_hook_active": true}),
    );
    assert_eq!(subagentes(&p)[0]["resumo"], "primeira entrega");
    parar(&p, ID, "segunda execução");
    assert_eq!(subagentes(&p)[0]["resumo"], "segunda execução");
    assert!(bruto(&p, ID).contains("segunda execução"));
    entregar(&p, ID, "terceira entrega");
    parar(&p, ID, "tchau");
    assert_eq!(subagentes(&p)[0]["resumo"], "terceira entrega");
    // Ordem real do Claude Code 2.1.358: a parada vem antes, com o texto da entrega.
    parar(&p, ID, "quarta entrega");
    entregar(&p, ID, "quarta entrega");
    assert_eq!(subagentes(&p)[0]["resumo"], "quarta entrega");
    parar(&p, ID, "quinta, sem entrega");
    assert_eq!(subagentes(&p)[0]["resumo"], "quinta, sem entrega");
}

/// O plugin vale em todos os projetos: sem o roteador instalado, ou desligado, nada é escrito.
#[test]
fn projeto_sem_roteador_nao_recebe_arquivos() {
    let p = Projeto::novo();
    fs::write(p.estado().join("modo"), "off").unwrap();
    entregar(&p, ID, "texto");
    parar(&p, ID, "texto");
    assert!(!p.estado().join("relatorios").exists());
    fs::remove_dir_all(p.raiz().join(".claude")).unwrap();
    entregar(&p, ID, "texto");
    parar(&p, ID, "texto");
    assert!(!p.raiz().join(".claude").exists());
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

/// Pergunta simples sobre a tarefa que já tem subagente: devolve o texto injetado.
fn perguntar(p: &Projeto) -> String {
    assert_eq!(subagentes(p).len(), 1);
    let tarefa = p.tarefa();
    p.responder(json!({
        "nivel": {"choice": "simples", "confidence": 0.99},
        "especialista": {"choice": "general-purpose", "confidence": 0.9},
        "risco": {"noul": 0.0}, "entregavel_texto": {"noul": 0.9}}));
    let transcricao = p.base().join("t.jsonl");
    let fala = json!({"type": "assistant", "message": {"model": "claude-haiku-5-5",
        "usage": {"input_tokens": 60_000}}});
    fs::write(&transcricao, format!("{fala}\n")).unwrap();
    let v = p.evento(
        "UserPromptSubmit",
        json!({"prompt": format!("@{tarefa} o que falta nisso?"),
            "transcript_path": transcricao}),
    );
    assert_eq!((p.tarefa(), subagentes(p).len()), (tarefa, 1));
    v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap()
        .to_string()
}

/// O subagente terminado não obriga a delegar a pergunta seguinte, nem pede aviso.
#[test]
fn subagente_anterior_nao_impede_a_resposta_direta() {
    let p = projeto();
    pre(&p);
    post(&p, ID);
    parar(&p, ID, "pronto");
    let texto = perguntar(&p);
    assert!(texto.contains("responda você mesmo"), "{texto}");
    assert!(!texto.contains("[subagente]"), "{texto}");
}

/// Com o fim não registrado, a resposta segue direta, mas o texto diz quem consta em andamento.
#[test]
fn resposta_direta_avisa_do_subagente_em_andamento() {
    let p = projeto();
    pre(&p);
    post(&p, ID);
    let texto = perguntar(&p);
    assert!(texto.contains("responda você mesmo"), "{texto}");
    assert!(texto.contains("Consta como em andamento"), "{texto}");
    assert!(texto.contains("`a1b2`"), "{texto}");
    assert!(texto.contains("SendMessage"), "{texto}");
}

/// Despacho sem `agent_id` não tem a quem mandar mensagem.
#[test]
fn despacho_sem_id_nao_gera_aviso() {
    let p = projeto();
    pre(&p);
    let texto = perguntar(&p);
    assert!(texto.contains("responda você mesmo"), "{texto}");
    assert!(!texto.contains("[subagente]"), "{texto}");
}
