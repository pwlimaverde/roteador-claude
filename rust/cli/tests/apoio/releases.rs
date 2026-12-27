//! GitHub Releases de mentira: publica pacotes assinados e guarda os pedidos recebidos.
//! O download redireciona para outra porta, como o GitHub faz para outro host.

use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::json;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Dados {
    versao: String,
    arquivos: BTreeMap<String, Vec<u8>>,
    pedidos: Vec<String>,
}

pub struct Releases {
    pub api: String,
    dados: Arc<Mutex<Dados>>,
}

fn par() -> Ed25519KeyPair {
    Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap()
}

pub fn chave() -> Vec<u8> {
    par().public_key().as_ref().to_vec()
}

pub fn assinar(dado: &[u8]) -> Vec<u8> {
    par().sign(dado).as_ref().to_vec()
}

pub fn soma(dado: &[u8]) -> String {
    let d = ring::digest::digest(&ring::digest::SHA256, dado);
    d.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// `.tar.gz` com arquivos executáveis: (caminho, conteúdo).
pub fn pacote(arquivos: &[(String, String)]) -> Vec<u8> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gz);
    for (nome, texto) in arquivos {
        let mut h = tar::Header::new_gnu();
        h.set_size(texto.len() as u64);
        h.set_mode(0o755);
        tar.append_data(&mut h, nome, texto.as_bytes()).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

impl Releases {
    pub fn novo() -> Releases {
        let dados = Arc::new(Mutex::new(Dados::default()));
        let blob = escutar(dados.clone(), String::new());
        let api = escutar(dados.clone(), blob);
        Releases { api, dados }
    }

    /// Publica `versao` com o pacote do `alvo`, somado e assinado.
    pub fn publicar(&self, versao: &str, alvo: &str, pacote: Vec<u8>) {
        let nome = format!("roteador-v{versao}-{alvo}.tar.gz");
        let somas = format!("{}  {nome}\n", soma(&pacote)).into_bytes();
        let mut d = self.dados.lock().unwrap();
        d.versao = versao.into();
        d.arquivos.clear();
        d.arquivos.insert("SHA256SUMS.sig".into(), assinar(&somas));
        d.arquivos.insert("SHA256SUMS".into(), somas);
        d.arquivos.insert(nome, pacote);
    }

    /// Altera um arquivo já publicado, sem somar nem assinar de novo.
    pub fn adulterar(&self, parte_do_nome: &str) {
        let mut d = self.dados.lock().unwrap();
        let (_, dado) = d
            .arquivos
            .iter_mut()
            .find(|(n, _)| n.ends_with(parte_do_nome))
            .unwrap();
        dado[0] ^= 1;
    }

    /// Cabeçalhos dos pedidos cujo caminho contém `parte`.
    pub fn pedidos(&self, parte: &str) -> Vec<String> {
        let d = self.dados.lock().unwrap();
        let bate = |p: &&String| p.lines().next().unwrap_or("").contains(parte);
        d.pedidos.iter().filter(bate).cloned().collect()
    }
}

/// Atende para sempre em uma porta local. Com `blob`, é a API; sem, o servidor de arquivos.
fn escutar(dados: Arc<Mutex<Dados>>, blob: String) -> String {
    let escuta = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", escuta.local_addr().unwrap());
    let api = base.clone();
    std::thread::spawn(move || {
        for fluxo in escuta.incoming().flatten() {
            atender(fluxo, &dados, &api, &blob);
        }
    });
    base
}

fn atender(mut fluxo: TcpStream, dados: &Mutex<Dados>, api: &str, blob: &str) {
    let (mut pedido, mut byte) = (Vec::new(), [0u8; 1]);
    while !pedido.ends_with(b"\r\n\r\n") && fluxo.read(&mut byte).is_ok_and(|n| n == 1) {
        pedido.push(byte[0]);
    }
    let pedido = String::from_utf8_lossy(&pedido).to_lowercase();
    let mut d = dados.lock().unwrap();
    d.pedidos.push(pedido.clone());
    let caminho = pedido.split(' ').nth(1).unwrap_or("").to_string();
    let nome = caminho.rsplit('/').next().unwrap_or("");
    let arquivo = d.arquivos.iter().find(|(n, _)| n.to_lowercase() == nome);
    let (status, extra, corpo) = if blob.is_empty() {
        ("200 OK", String::new(), arquivo.unwrap().1.clone())
    } else if caminho.ends_with("/releases/latest") {
        let itens: Vec<_> = d
            .arquivos
            .keys()
            .map(|n| json!({"name": n, "url": format!("{api}/asset/{n}")}))
            .collect();
        let v = json!({"tag_name": format!("v{}", d.versao), "assets": itens});
        ("200 OK", String::new(), v.to_string().into_bytes())
    } else {
        let destino = format!("location: {blob}/blob/{nome}\r\n");
        ("302 Found", destino, Vec::new())
    };
    drop(d);
    let cabeca = format!(
        "HTTP/1.1 {status}\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n",
        corpo.len()
    );
    let _ = fluxo.write_all(cabeca.as_bytes());
    let _ = fluxo.write_all(&corpo);
}
