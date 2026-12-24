//! Núcleo puro do roteador (plano 49, M5.1): sem arquivo, rede, relógio nem ambiente.
//!
//! Espelha `python/roteador_motor/nucleo/`: a mesma entrada dá a mesma saída, e a
//! paridade é conferida caso a caso pelo corpus de contrato.

pub mod config;
pub mod interno;
pub mod json;
pub mod mascarar;
pub mod politica;
pub mod pyjson;
pub mod tarefas;
pub mod tempo;
pub mod texto;

/// Versão do motor gravada no log (`versao_motor`).
pub const VERSAO_MOTOR: &str = env!("CARGO_PKG_VERSION");
