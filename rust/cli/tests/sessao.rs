//! Início de sessão: aviso de versão e skills esquecidas quando o contexto é descartado.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod apoio;

use apoio::Projeto;
use serde_json::json;
use std::fs;

#[test]
fn avisa_quando_motor_e_plugin_diferem() {
    let aviso = |versao: &str, source: &str| {
        let p = Projeto::novo().variavel("ROTEADOR_VERSAO_PLUGIN", versao);
        let v = p.evento("SessionStart", json!({"source": source}));
        v["systemMessage"].as_str().map(str::to_string)
    };
    assert_eq!(aviso(env!("CARGO_PKG_VERSION"), "startup"), None);
    let texto = aviso("99.1.0", "startup").unwrap();
    assert!(
        texto.contains("99.1.0") && texto.contains("bin/"),
        "{texto}"
    );
    assert_eq!(aviso("99.1.0", "compact"), None);

    // Junto do aviso da chave, sem substituí-lo.
    let p = Projeto::novo()
        .variavel("ROTEADOR_VERSAO_PLUGIN", "99.1.0")
        .variavel("TYPESAFE_API_KEY", "")
        .variavel("ROTEADOR_CLASSIFICADOR", "");
    let v = p.evento("SessionStart", json!({"source": "startup"}));
    let texto = v["systemMessage"].as_str().unwrap();
    assert!(
        texto.contains("TYPESAFE_API_KEY") && texto.contains("99.1.0"),
        "{texto}"
    );
}

#[test]
fn skill_volta_completa_depois_de_descartar_o_contexto() {
    let p = Projeto::novo();
    // Só o modo `skills` abrevia a instrução; no `on`, cada delegação leva o caminho.
    fs::write(p.estado().join("modo"), "skills").unwrap();
    let pasta = p.raiz().join(".context/skills/deploy");
    fs::create_dir_all(&pasta).unwrap();
    let texto = "---\nname: deploy\ndescription: publica\n---\ncorpo\n";
    fs::write(pasta.join("SKILL.md"), texto).unwrap();
    p.responder(json!({
        "nivel": {"choice": "rotina", "confidence": 0.99},
        "especialista": {"choice": "general-purpose", "confidence": 0.9},
        "skill": {"choice": "deploy", "confidence": 0.99},
        "risco": {"noul": 0.0}}));
    let completa = |t: &str| t.contains("skills/deploy/SKILL.md");
    assert!(completa(&p.mensagem("$deploy publica a versão nova")));
    assert!(!completa(&p.mensagem("$deploy publica a versão nova")));
    for source in ["compact", "clear"] {
        // Num subagente, o contexto da sessão principal continua inteiro.
        p.evento("SessionStart", json!({"source": source, "agent_id": "a1"}));
        assert!(!completa(&p.mensagem("$deploy publica a versão nova")));
        p.evento("SessionStart", json!({"source": source}));
        assert!(completa(&p.mensagem("$deploy publica a versão nova")));
        assert!(!completa(&p.mensagem("$deploy publica a versão nova")));
    }
}
