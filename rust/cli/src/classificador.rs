//! Porta do classificador e os três adaptadores (port de `adaptadores/classificador_*.py`).
//!
//! - `gravado`: respostas de arquivo (`ROTEADOR_RESPOSTAS`), só com
//!   `ROTEADOR_CLASSIFICADOR=gravado` no ambiente (corpus e paridade, sem rede);
//! - `regras`: não responde nada (a política decide pelos atalhos e padrões);
//! - `jev`: HTTP com `ureq` 3 (síncrono, sem tokio), rustls com o provedor `ring` e prazo
//!   de ponta a ponta (`timeout_global`). A chave vem só do ambiente.
//!
//! Erro sai como código curto (`chave_ausente`, `timeout`, `http_<status>`,
//! `rede_<tipo>`, `resposta_invalida`), nunca o corpo da resposta.

use roteador_nucleo::json::{campo, numero, texto_py, verdadeiro};
use serde_json::{json, Map, Value};
use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const MODELO_PADRAO: &str = "jev-1.13.0";
pub const URL_PADRAO: &str = "https://api.typesafe.ai/v1/systemone";
const VAR_CHAVE_PLUGIN: &str = "CLAUDE_PLUGIN_OPTION_CHAVE_CLASSIFICADOR";

/// Resultado de uma consulta.
#[derive(Debug, PartialEq)]
pub enum Erro {
    /// `FalhaClassificador(motivo)`: a decisão de segurança é aplicada.
    Falha(String),
    /// Exceção de outro tipo no Python (o gancho inteiro vira "erro interno").
    Interno(&'static str),
}

/// Respostas por pergunta e o tempo em ms.
pub type Resultado = Result<(Map<String, Value>, Value), Erro>;

/// Porta `Classificador`.
pub trait Classificador {
    fn classificar(&self, estado: &Value, perguntas: &Map<String, Value>) -> Resultado;
}

pub struct Gravado {
    pub arquivo: String,
}

impl Classificador for Gravado {
    fn classificar(&self, _estado: &Value, perguntas: &Map<String, Value>) -> Resultado {
        let dados = fs::read_to_string(&self.arquivo)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .ok_or_else(|| Erro::Falha("resposta_invalida".into()))?;
        // `dados.get` num JSON que não é objeto: AttributeError no Python.
        let Value::Object(dados) = dados else {
            return Err(Erro::Interno("AttributeError"));
        };
        if let Some(f) = dados.get("falha").filter(|f| verdadeiro(f)) {
            return Err(Erro::Falha(texto_py(f)));
        }
        let respostas = match dados.get("respostas") {
            Some(Value::Object(m)) => m.clone(),
            Some(v) if verdadeiro(v) => return Err(Erro::Interno("AttributeError")),
            _ => Map::new(),
        };
        // Só as perguntas feitas: o classificador real não responde o que não foi perguntado.
        let filtradas = respostas
            .into_iter()
            .filter(|(k, _)| perguntas.contains_key(k))
            .collect();
        Ok((filtradas, json!(0)))
    }
}

pub struct Regras;

impl Classificador for Regras {
    fn classificar(&self, _estado: &Value, _perguntas: &Map<String, Value>) -> Resultado {
        Ok((Map::new(), json!(0)))
    }
}

/// Configuração do adaptador HTTP (mesmas chaves e padrões do Python).
pub struct Jev {
    pub url: String,
    pub timeout: Duration,
    pub modelo: String,
    pub chave_env: String,
}

fn texto_conf<'a>(a: &'a Value, b: &'a Value, chave: &str) -> Option<&'a str> {
    [campo(a, chave), campo(b, chave)]
        .into_iter()
        .find(|v| verdadeiro(v))
        .and_then(Value::as_str)
}

impl Jev {
    pub fn de_config(config: &Value) -> Self {
        let cls = campo(config, "classificador");
        let jev = campo(config, "jev");
        let url = texto_conf(cls, jev, "url")
            .unwrap_or(URL_PADRAO)
            .to_string();
        let timeout_s = [campo(cls, "timeout_s"), campo(jev, "timeout_s")]
            .into_iter()
            .find(|v| verdadeiro(v))
            .and_then(|v| match v {
                Value::String(s) => s.trim().parse::<f64>().ok(),
                outro => numero(outro),
            })
            .filter(|s| s.is_finite() && *s > 0.0)
            // Teto de um dia: acima disso `Duration::from_secs_f64` pode entrar em pânico
            // e o prazo somado ao `Instant` estouraria; para o Python é espera "infinita".
            .map(|s| s.min(86_400.0))
            .unwrap_or(4.0);
        let modelo_env = campo(cls, "modelo_env")
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("ROTEADOR_JEV_MODELO");
        let modelo = std::env::var(modelo_env)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .or_else(|| texto_conf(cls, jev, "modelo").map(str::to_string))
            .unwrap_or_else(|| MODELO_PADRAO.into());
        let chave_env = campo(cls, "chave_env")
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("TYPESAFE_API_KEY")
            .to_string();
        Jev {
            url,
            timeout: Duration::from_secs_f64(timeout_s),
            modelo,
            chave_env,
        }
    }

    fn chave(&self) -> String {
        std::env::var(&self.chave_env)
            .ok()
            .filter(|v| !v.is_empty())
            .or_else(|| std::env::var(VAR_CHAVE_PLUGIN).ok())
            .unwrap_or_default()
            .trim()
            .to_string()
    }

    fn agente(&self) -> ureq::Agent {
        use ureq::tls::{TlsConfig, TlsProvider};
        // `ring` foi marcado como obsoleto no rustls 0.23.48 só por não ter troca de chaves
        // pós-quântica; o `aws-lc-rs` pede compilação C pesada e pesa no musl (D51).
        #[allow(deprecated)]
        let provedor = Arc::new(rustls::crypto::ring::default_provider());
        ureq::Agent::config_builder()
            .timeout_global(Some(self.timeout))
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::Rustls)
                    .unversioned_rustls_crypto_provider(provedor)
                    .build(),
            )
            .build()
            .new_agent()
    }
}

/// Código curto da falha de rede (o nome da exceção que o Python veria).
fn codigo_do_erro(erro: &ureq::Error) -> String {
    match erro {
        ureq::Error::StatusCode(c) => format!("http_{c}"),
        ureq::Error::Timeout(_) => "timeout".into(),
        ureq::Error::Json(_) => "rede_JSONDecodeError".into(),
        ureq::Error::Io(e) if e.kind() == std::io::ErrorKind::TimedOut => "timeout".into(),
        ureq::Error::Io(_) => "rede_OSError".into(),
        _ => "rede_URLError".into(),
    }
}

impl Classificador for Jev {
    fn classificar(&self, estado: &Value, perguntas: &Map<String, Value>) -> Resultado {
        let segredo = self.chave();
        if segredo.is_empty() {
            return Err(Erro::Falha("chave_ausente".into()));
        }
        let corpo = json!({"model": self.modelo, "state": estado, "questions": perguntas});
        let inicio = Instant::now();
        let resposta = self
            .agente()
            .post(&self.url)
            .header("Authorization", &format!("Bearer {segredo}"))
            .header("Content-Type", "application/json")
            // Mesmo corpo do Python (`json.dumps(..., ensure_ascii=False)`); o `send_json` recua.
            .send(roteador_nucleo::pyjson::compacto(&corpo));
        let dados: Value = match resposta {
            Ok(mut r) => r
                .body_mut()
                .read_json()
                .map_err(|e| Erro::Falha(codigo_do_erro(&e)))?,
            Err(e) => return Err(Erro::Falha(codigo_do_erro(&e))),
        };
        let Value::Object(dados) = dados else {
            return Err(Erro::Falha("resposta_invalida".into()));
        };
        let respostas = match dados.get("answers") {
            Some(Value::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        Ok((respostas, json!(inicio.elapsed().as_millis() as u64)))
    }
}

/// Adaptador pedido: `gravado` só pelo ambiente; senão `classificador.tipo` (`jev` | `regras`).
pub fn escolher(config: &Value) -> Box<dyn Classificador> {
    if std::env::var("ROTEADOR_CLASSIFICADOR").as_deref() == Ok("gravado") {
        return Box::new(Gravado {
            arquivo: std::env::var("ROTEADOR_RESPOSTAS").unwrap_or_default(),
        });
    }
    match campo(campo(config, "classificador"), "tipo").as_str() {
        Some("regras") => Box::new(Regras),
        _ => Box::new(Jev::de_config(config)),
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod testes {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread;

    /// Servidor HTTP local falso: responde uma vez com `status` e `corpo` e devolve o pedido.
    fn servidor(status: u16, corpo: &'static str) -> (String, thread::JoinHandle<String>) {
        let escuta = TcpListener::bind("127.0.0.1:0").expect("porta local");
        let url = format!(
            "http://{}/v1/systemone",
            escuta.local_addr().expect("endereço")
        );
        let alca = thread::spawn(move || {
            let (conexao, _) = escuta.accept().expect("conexão");
            let mut leitor = BufReader::new(conexao.try_clone().expect("clone"));
            let mut cabecalhos = String::new();
            let mut tamanho = 0usize;
            loop {
                let mut linha = String::new();
                if leitor.read_line(&mut linha).unwrap_or(0) == 0 || linha == "\r\n" {
                    break;
                }
                if let Some(v) = linha.to_lowercase().strip_prefix("content-length:") {
                    tamanho = v.trim().parse().unwrap_or(0);
                }
                cabecalhos.push_str(&linha);
            }
            let mut bytes = vec![0u8; tamanho];
            let _ = leitor.read_exact(&mut bytes);
            if cabecalhos
                .to_lowercase()
                .contains("transfer-encoding: chunked")
            {
                // Corpo em pedaços: `<tamanho hex>\r\n<dados>\r\n`, até o pedaço vazio.
                loop {
                    let mut linha = String::new();
                    if leitor.read_line(&mut linha).unwrap_or(0) == 0 {
                        break;
                    }
                    let n = usize::from_str_radix(linha.trim(), 16).unwrap_or(0);
                    let mut pedaco = vec![0u8; n + 2];
                    let _ = leitor.read_exact(&mut pedaco);
                    if n == 0 {
                        break;
                    }
                    bytes.extend_from_slice(&pedaco[..n]);
                }
            }
            let mut conexao = conexao;
            let _ = write!(
                conexao,
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{corpo}",
                corpo.len()
            );
            format!("{cabecalhos}\n{}", String::from_utf8_lossy(&bytes))
        });
        (url, alca)
    }

    fn jev(url: String, chave_env: &str) -> Jev {
        Jev {
            url,
            timeout: Duration::from_secs(5),
            modelo: "jev-teste".into(),
            chave_env: chave_env.into(),
        }
    }

    fn perguntas() -> Map<String, Value> {
        let mut p = Map::new();
        p.insert("nivel".into(), json!({"type": "choice"}));
        p
    }

    #[test]
    fn http_com_servidor_local_falso() {
        // Variável exclusiva deste teste (os testes rodam em paralelo no mesmo processo).
        std::env::set_var("ROTEADOR_TESTE_CHAVE_OK", "segredo-de-teste");
        let (url, alca) = servidor(200, r#"{"answers": {"nivel": {"choice": "rotina"}}}"#);
        let (respostas, _ms) = jev(url, "ROTEADOR_TESTE_CHAVE_OK")
            .classificar(&json!({"mensagem": "oi"}), &perguntas())
            .expect("resposta");
        assert_eq!(respostas.get("nivel"), Some(&json!({"choice": "rotina"})));
        let pedido = alca.join().expect("servidor");
        assert!(
            pedido.contains("authorization: Bearer segredo-de-teste")
                || pedido.contains("Authorization: Bearer segredo-de-teste")
        );
        assert!(
            pedido.contains("{\"model\": \"jev-teste\", \"state\": {\"mensagem\": \"oi\"}"),
            "{pedido}"
        );
    }

    #[test]
    fn http_status_vira_codigo_curto() {
        std::env::set_var("ROTEADOR_TESTE_CHAVE_500", "x");
        let (url, alca) = servidor(503, r#"{"erro": "eco da mensagem"}"#);
        let r = jev(url, "ROTEADOR_TESTE_CHAVE_500").classificar(&json!({}), &perguntas());
        assert_eq!(r, Err(Erro::Falha("http_503".into())));
        let _ = alca.join();
    }

    #[test]
    fn sem_chave_nao_chama_a_rede() {
        let r = jev(
            "http://127.0.0.1:9/".into(),
            "ROTEADOR_TESTE_CHAVE_INEXISTENTE",
        )
        .classificar(&json!({}), &perguntas());
        if std::env::var(VAR_CHAVE_PLUGIN).is_err() {
            assert_eq!(r, Err(Erro::Falha("chave_ausente".into())));
        }
    }

    #[test]
    fn gravado_filtra_perguntas() {
        let pasta = std::env::temp_dir().join(format!("roteador-cls-{}", std::process::id()));
        let _ = fs::create_dir_all(&pasta);
        let arq = pasta.join("r.json");
        let _ = fs::write(
            &arq,
            r#"{"respostas": {"nivel": {"choice": "simples"}, "skill": {}}}"#,
        );
        let g = Gravado {
            arquivo: arq.to_string_lossy().into_owned(),
        };
        let (r, ms) = g.classificar(&json!({}), &perguntas()).expect("ok");
        assert_eq!(r.len(), 1);
        assert_eq!(ms, json!(0));
        let _ = fs::write(&arq, r#"{"falha": "timeout"}"#);
        assert_eq!(
            g.classificar(&json!({}), &perguntas()),
            Err(Erro::Falha("timeout".into()))
        );
        let _ = fs::remove_dir_all(&pasta);
    }
}
