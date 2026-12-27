//! O gancho `Stop` pede o relatório uma única vez, e só quando a tarefa mudou o repositório.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod apoio;

use apoio::Projeto;
use serde_json::{json, Value};
use std::fs;

fn iniciar(p: &Projeto) {
    p.responder(json!({
        "nivel": {"choice": "rotina", "confidence": 0.99},
        "especialista": {"choice": "general-purpose", "confidence": 0.9},
        "risco": {"noul": 0.0}}));
    p.mensagem("cria o endpoint de exportação de pedidos");
}

fn parar(p: &Projeto, dados: Value) -> Option<String> {
    let v = p.evento("Stop", dados);
    assert!(v.is_null() || v["decision"] == "block", "{v}");
    v["reason"].as_str().map(str::to_string)
}

fn mudar(p: &Projeto) {
    fs::write(p.raiz().join("novo.rs"), "fn x() {}").unwrap();
}

#[test]
fn pede_uma_vez_quando_o_repositorio_mudou() {
    for com_commit in [false, true] {
        let p = Projeto::com_git();
        iniciar(&p);
        assert_eq!(parar(&p, json!({})), None, "sem mudança não pede");
        mudar(&p);
        if com_commit {
            p.commit("novo");
        }
        let texto = parar(&p, json!({"background_tasks": [{"type": "shell"}]})).unwrap();
        assert!(texto.contains(&p.tarefa()) && texto.contains("relatorio --projeto"));
        assert_eq!(parar(&p, json!({})), None, "segunda parada não pede");
    }
}

/// O repositório já estava sujo quando a tarefa nasceu.
#[test]
fn pede_quando_muda_arquivo_que_ja_estava_sujo() {
    for arquivo in ["a.rs", "nova pasta/b.rs"] {
        let p = Projeto::com_git();
        fs::create_dir_all(p.raiz().join("nova pasta")).unwrap();
        fs::write(p.raiz().join("a.rs"), "1").unwrap();
        p.git(&["add", "a.rs"]);
        p.git(&["commit", "-q", "-m", "a"]);
        fs::write(p.raiz().join("a.rs"), "22").unwrap();
        fs::write(p.raiz().join("nova pasta/a.rs"), "1").unwrap();
        fs::write(p.raiz().join("nova pasta/b.rs"), "1").unwrap();
        iniciar(&p);
        assert_eq!(
            parar(&p, json!({})),
            None,
            "{arquivo}: sem mudança não pede"
        );
        fs::write(p.raiz().join(arquivo), "333").unwrap();
        assert!(parar(&p, json!({})).is_some(), "{arquivo}");
    }
}

/// Os arquivos do próprio roteador mudam a cada mensagem e não contam, mesmo fora do `.gitignore`.
#[test]
fn estado_do_roteador_nao_conta_como_mudanca() {
    let p = Projeto::com_git();
    fs::write(p.raiz().join(".gitignore"), "").unwrap();
    p.commit("tudo");
    iniciar(&p);
    assert_eq!(parar(&p, json!({})), None);
}

#[test]
fn nao_pede_fora_de_hora() {
    let p = Projeto::com_git();
    iniciar(&p);
    mudar(&p);
    assert_eq!(parar(&p, json!({"stop_hook_active": true})), None);
    let rodando = json!({"background_tasks": [{"type": "subagent", "status": "running"}]});
    assert_eq!(parar(&p, rodando), None);
    for modo in ["off", "sombra"] {
        fs::write(p.estado().join("modo"), modo).unwrap();
        assert_eq!(parar(&p, json!({})), None, "{modo}");
    }
    fs::write(p.estado().join("modo"), "on").unwrap();
    p.config(|c| c["relatorios"]["lembrete"] = json!(false));
    assert_eq!(parar(&p, json!({})), None);
    p.config(|_| {});
    // Nenhuma das recusas gastou o pedido, e a volta do subagente é um turno sem mensagem nova.
    assert!(parar(&p, json!({})).is_some());
}

#[test]
fn nao_pede_em_retomada_nem_com_relatorio_nem_fora_do_git() {
    let p = Projeto::com_git().variavel("ROTEADOR_CONTINUIDADE_ORIGEM", "s0");
    iniciar(&p);
    mudar(&p);
    assert_eq!(parar(&p, json!({})), None);

    let p = Projeto::com_git();
    iniciar(&p);
    mudar(&p);
    p.mensagem("[continuidade] retomada automática");
    assert_eq!(parar(&p, json!({})), None);

    let p = Projeto::com_git();
    iniciar(&p);
    mudar(&p);
    let texto = "## Objetivo\na\n## O que foi feito\nb\n## Resultado\nc\n## Pendências\nd\n";
    let id = p.tarefa();
    let args = [
        "relatorio",
        "salvar",
        "--tarefa",
        &id,
        "--tipo",
        "correcao",
        "--situacao",
        "parcial",
    ];
    assert_eq!(p.rodar(&args, texto).0, 0);
    assert_eq!(parar(&p, json!({})), None);

    let p = Projeto::novo();
    iniciar(&p);
    mudar(&p);
    assert_eq!(parar(&p, json!({})), None);
}

#[test]
fn o_pedido_ao_subagente_traz_os_topicos_e_o_comando() {
    let p = Projeto::novo();
    for (modo, marca) in [("on", "[delegação]"), ("skills", "[relatório]")] {
        fs::write(p.estado().join("modo"), modo).unwrap();
        let v = p.evento("SessionStart", json!({"source": "startup"}));
        let t = v["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        for trecho in [marca, "## Pendências", "1.500", "relatorio --projeto"] {
            assert!(t.contains(trecho), "{modo}: falta {trecho}: {t}");
        }
        assert!(t.chars().count() < 6000, "{modo}: {}", t.chars().count());
    }
}
