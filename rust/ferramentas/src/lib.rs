//! Ferramentas de desenvolvimento do roteador: corpus de contrato, medição de partida e a
//! reversão da troca dos ganchos do VPS. Não vão para o plugin.

pub mod corpus;
pub mod medir;
// systemd, dono e modo de arquivo: só faz sentido (e só compila) em Unix.
#[cfg(unix)]
pub mod troca;
