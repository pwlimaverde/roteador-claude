//! Pausa do classificador depois de falhas seguidas e corte de agentes à vista.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod apoio;

use apoio::Projeto;
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Servidor local que falha (503) ou responde vazio, contando as conexões.
struct Servidor {
    url: String,
    conexoes: Arc<AtomicUsize>,
    falha: Arc<AtomicBool>,
    /// Último pedido recebido, com o cabeçalho.
    pedido: Arc<Mutex<String>>,
}

fn servidor() -> Servidor {
    let escuta = TcpListener::bind("127.0.0.1:0").unwrap();
    let s = Servidor {
        url: format!("http://{}/v1", escuta.local_addr().unwrap()),
        conexoes: Arc::default(),
        falha: Arc::new(AtomicBool::new(true)),
        pedido: Arc::default(),
    };
    let (conexoes, falha) = (s.conexoes.clone(), s.falha.clone());
    let recebido = s.pedido.clone();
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
            *recebido.lock().unwrap() = String::from_utf8_lossy(&pedido).into_owned();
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

/// Os exemplos do projeto vão ao classificador depois dos neutros, só no nível deles: até 8, sem
/// vazios e cortados em 120 caracteres.
#[test]
fn exemplos_do_projeto_chegam_ao_classificador() {
    let s = servidor();
    s.falha.store(false, Ordering::SeqCst);
    let p = Projeto::novo()
        .variavel("ROTEADOR_CLASSIFICADOR", "")
        .variavel("ROTEADOR_JEV_URL", &s.url);
    let mut dificil = vec![
        json!("  exemplo-0  "),
        json!(" "),
        json!(7),
        json!("ç".repeat(200)),
    ];
    dificil.extend((2..12).map(|i| json!(format!("exemplo-{i}"))));
    p.config(|c| c["classificador"]["exemplos"] = json!({ "dificil": dificil }));
    p.mensagem("cria o endpoint de exportação de pedidos");

    let pedido = s.pedido.lock().unwrap().clone();
    let corpo: Value = serde_json::from_str(pedido.split_once("\r\n\r\n").unwrap().1).unwrap();
    let mut listas = Vec::new();
    juntar_exemplos(&corpo, &mut listas);
    let com: Vec<_> = listas
        .iter()
        .filter(|l| l.iter().any(|e| e.contains("exemplo-")))
        .collect();
    assert_eq!(com.len(), 1, "só o nível `dificil`");
    let inicio = com[0].iter().position(|e| e == "exemplo-0").unwrap();
    assert!(inicio > 0, "os neutros vêm antes");
    let mut esperado = vec!["exemplo-0".to_string(), "ç".repeat(120)];
    esperado.extend((2..8).map(|i| format!("exemplo-{i}")));
    assert_eq!(com[0][inicio..], esperado);
}

/// Todas as listas `examples` do pedido.
fn juntar_exemplos(v: &Value, listas: &mut Vec<Vec<String>>) {
    if let Some(l) = v.get("examples").and_then(Value::as_array) {
        listas.push(l.iter().filter_map(|e| Some(e.as_str()?.into())).collect());
    }
    match v {
        Value::Object(m) => m.values().for_each(|x| juntar_exemplos(x, listas)),
        Value::Array(l) => l.iter().for_each(|x| juntar_exemplos(x, listas)),
        _ => {}
    }
}
