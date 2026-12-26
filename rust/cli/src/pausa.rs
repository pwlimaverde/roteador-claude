//! Pausa do classificador: depois de falhas seguidas de rede ou do serviço, os ganchos deixam de
//! chamá-lo por alguns minutos, em vez de gastar o prazo inteiro a cada mensagem.
//!
//! Estado em `<estado>/classificador.json`. O compactador e o `avaliar` não passam por aqui.

use crate::armazem::{gravar_json, ler_json, travar};
use crate::caminhos::Caminhos;
use crate::relogio::agora;
use roteador_nucleo::json::campo;
use roteador_nucleo::tempo::{escrever_iso, ler_iso};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;

const FALHAS_SEGUIDAS: u64 = 3;
const PAUSA_S: i64 = 300;
/// Motivo da falha enquanto a pausa vale.
pub const PAUSADO: &str = "pausado";

fn arquivo(c: &Caminhos) -> PathBuf {
    c.estado.join("classificador.json")
}

/// Falha do serviço ou do caminho até ele. Chave ausente, endereço recusado e pedido inválido
/// não passam com o tempo: não contam.
fn conta(motivo: &str) -> bool {
    motivo == "timeout"
        || motivo == "http_429"
        || motivo.starts_with("rede_")
        || (motivo.starts_with("http_5") && motivo.len() == 8)
}

/// Ainda na pausa? Um prazo além do possível (relógio atrasado depois da falha) não vale.
pub fn pausado(c: &Caminhos) -> bool {
    let ate = ler_json(&arquivo(c)).and_then(|v| ler_iso(campo(&v, "pausado_ate").as_str()?));
    ate.is_some_and(|ate| (1..=PAUSA_S).contains(&(ate - agora())))
}

/// Anota o resultado de uma consulta: um sucesso zera; a partir da terceira falha seguida, cada
/// nova falha renova a pausa.
pub fn anotar(c: &Caminhos, falha: Option<&str>) {
    let arq = arquivo(c);
    if falha.is_some_and(|f| !conta(f)) || (falha.is_none() && !arq.exists()) {
        return;
    }
    let _ = (|| -> std::io::Result<()> {
        let _trava = travar(
            &c.estado.join("classificador.lock"),
            Duration::from_millis(500),
        )?;
        let Some(motivo) = falha else {
            return std::fs::remove_file(&arq);
        };
        let antes = ler_json(&arq).unwrap_or(Value::Null);
        let falhas = campo(&antes, "falhas").as_u64().unwrap_or(0) + 1;
        let ate = (falhas >= FALHAS_SEGUIDAS).then(|| escrever_iso(agora() + PAUSA_S));
        gravar_json(
            &arq,
            &json!({"falhas": falhas, "motivo": motivo, "pausado_ate": ate}),
        )
    })();
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn so_conta_falha_que_passa_com_o_tempo() {
        for m in ["timeout", "http_429", "http_503", "rede_indisponivel"] {
            assert!(conta(m), "{m}");
        }
        for m in [
            "chave_ausente",
            "url_recusada",
            "http_401",
            "http_400",
            "resposta_invalida",
        ] {
            assert!(!conta(m), "{m}");
        }
    }
}
