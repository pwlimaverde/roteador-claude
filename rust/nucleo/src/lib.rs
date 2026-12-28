//! Núcleo puro do roteador (plano 49, M5.1): sem arquivo, rede, relógio nem ambiente.
//!
//! A mesma entrada dá sempre a mesma saída, conferida caso a caso pelo corpus de contrato.

mod comandos;
pub mod config;
pub mod formato;
pub mod interno;
pub mod json;
pub mod mapa;
pub mod mascarar;
pub mod politica;
pub mod relatorio;
mod shell;
pub mod tarefas;
pub mod tempo;
pub mod texto;

/// Versão do motor gravada no log (`versao_motor`).
pub const VERSAO_MOTOR: &str = env!("CARGO_PKG_VERSION");
