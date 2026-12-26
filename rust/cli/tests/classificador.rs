//! Pausa do classificador depois de falhas seguidas e corte de agentes à vista.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod apoio;

use apoio::Projeto;
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

/// Servidor local que falha (503) ou responde vazio, contando as conexões.
struct Servidor {
    url: String,
    conexoes: Arc<AtomicUsize>,
    falha: Arc<AtomicBool>,
}

fn servidor() -> Servidor {
    let escuta = TcpListener::bind("127.0.0.1:0").unwrap();
    let s = Servidor {
        url: format!("http://{}/v1", escuta.local_addr().unwrap()),
        conexoes: Arc::default(),
        falha: Arc::new(AtomicBool::new(true)),
    };
    let (conexoes, falha) = (s.conexoes.clone(), s.falha.clone());
    std::thread::spawn(move || {
        for conexao in escuta.incoming() {
            let mut conexao = conexao.unwrap();
            conexoes.fetch_add(1, Ordering::SeqCst);
            // Lê o pedido inteiro: fechar com dados por ler derrubaria a resposta.
            let mut pedido = Vec::new();
            let mut parte = [0u8; 65536];
            loop {
                let n = conexao.read(&mut parte).unwrap_or(0);
                pedido.extend_from_slice(&parte[..n]);
                let texto = String::from_utf8_lossy(&pedido).to_lowercase();
                let completo = texto.split_once("\r\n\r\n").is_some_and(|(cab, _)| {
                    let corpo = pedido.len() - cab.len() - 4;
                    let tamanho = cab.split("content-length:").nth(1);
                    let tamanho = tamanho.and_then(|t| t.lines().next()?.trim().parse().ok());
                    tamanho.is_some_and(|t: usize| corpo >= t)
                });
                if n == 0 || completo {
                    break;
                }
            }
            let status = if falha.load(Ordering::SeqCst) {
                503
            } else {
                200
            };
            let corpo = r#"{"answers": {}}"#;
            let _ = write!(
                conexao,
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{corpo}",
                corpo.len()
            );
        }
    });
    s
}

#[test]
fn depois_de_tres_falhas_nao_chama_ate_o_prazo() {
    let s = servidor();
    let p = Projeto::novo()
        .variavel("ROTEADOR_CLASSIFICADOR", "")
        .variavel("ROTEADOR_JEV_URL", &s.url);
    let falha = |p: &Projeto| {
        p.mensagem("cria o endpoint de exportação de pedidos");
        p.json("sessoes/s1.json")["ultima"]["falha"].clone()
    };
    let conexoes = || s.conexoes.load(Ordering::SeqCst);
    for n in 1..=3 {
        assert_eq!((falha(&p), conexoes()), (json!("http_503"), n));
    }
    assert_eq!((falha(&p), conexoes()), (json!("pausado"), 3));
    let arq = p.estado().join("classificador.json");
    let vencer = || {
        let mut v = p.json("classificador.json");
        v["pausado_ate"] = json!("2020-01-01T00:00:00+00:00");
        fs::write(&arq, v.to_string()).unwrap();
    };
    // Passado o prazo, tenta uma vez; ainda fora, volta a pausar.
    vencer();
    assert_eq!((falha(&p), conexoes()), (json!("http_503"), 4));
    assert_eq!((falha(&p), conexoes()), (json!("pausado"), 4));
    // Um sucesso zera.
    vencer();
    s.falha.store(false, Ordering::SeqCst);
    assert_eq!((falha(&p), conexoes()), (Value::Null, 5));
    assert!(!arq.exists());
}

#[test]
fn chave_ausente_nao_conta_para_a_pausa() {
    let p = Projeto::novo()
        .variavel("ROTEADOR_CLASSIFICADOR", "")
        .variavel("TYPESAFE_API_KEY", "");
    for _ in 0..4 {
        p.mensagem("cria o endpoint de exportação de pedidos");
    }
    assert_eq!(
        p.json("sessoes/s1.json")["ultima"]["falha"],
        "chave_ausente"
    );
    assert!(!p.estado().join("classificador.json").exists());
}

#[test]
fn agentes_alem_do_limite_aparecem_como_cortados() {
    let p = Projeto::novo();
    let pasta = p.raiz().join(".claude/agents");
    fs::create_dir_all(&pasta).unwrap();
    for i in 0..120 {
        let texto = format!("---\nname: papel-{i:03}\ndescription: faz {i}\n---\ncorpo\n");
        fs::write(pasta.join(format!("papel-{i:03}.md")), texto).unwrap();
    }
    let cat: Value = serde_json::from_str(&p.rodar(&["catalogo", "--json"], "").1).unwrap();
    let n = cat["cortados"]["agentes"].as_u64().unwrap();
    assert!(n >= 20, "{n}");
    assert_eq!(cat["especialistas"].as_object().unwrap().len(), 100);
    let texto = p.rodar(&["catalogo"], "").1;
    let linha = format!("agentes cortados pelo limite do classificador: {n}");
    assert!(texto.contains(&linha), "{texto}");
    p.responder(json!({"nivel": {"choice": "rotina", "confidence": 0.9}}));
    p.mensagem("cria o endpoint de exportação de pedidos");
    let log = fs::read_to_string(p.estado().join("decisoes.jsonl")).unwrap();
    let ultima: Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
    assert_eq!(ultima["agentes_cortados"], n);
}
