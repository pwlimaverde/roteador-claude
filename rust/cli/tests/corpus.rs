//! Corpus de contrato contra o binário `roteador` construído nesta suíte.
//!
//! A lógica (montagem do projeto temporário, normalização, comparação) está em
//! `roteador-ferramentas` (`corpus.rs`), que também é usada por `roteador-ferramentas corpus`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use roteador_ferramentas::corpus;
use std::path::Path;

const BIN: &str = env!("CARGO_BIN_EXE_roteador");

#[test]
fn corpus_de_contrato_bate_com_o_esperado() {
    let motor = Path::new(BIN);
    let total = corpus::contar(None, &[]).expect("contar casos");
    assert!(total > 0, "corpus vazio");
    let diferencas = corpus::conferir(motor, None, &[]).expect("executar o corpus");
    let relatorio: Vec<String> = diferencas
        .iter()
        .map(|d| {
            format!(
                "DIFERENTE {}\n  esperado: {}\n  obtido:   {}",
                d.nome, d.esperado, d.obtido
            )
        })
        .collect();
    assert!(
        diferencas.is_empty(),
        "{} de {total} casos diferentes:\n{}",
        diferencas.len(),
        relatorio.join("\n")
    );
}
