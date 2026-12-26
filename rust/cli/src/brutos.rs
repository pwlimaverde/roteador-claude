//! Relatório integral de cada subagente, em `<estado>/relatorios/brutos/<agent_id>.md`.
//!
//! O texto chega por `SubagentHandback` (a ferramenta de entrega) ou pela última mensagem do
//! `SubagentStop`, e em qualquer ordem com o `PostToolUse` do `Agent`, que é quem liga o
//! subagente à tarefa. O arquivo é o ponto de encontro dos três eventos.

use crate::armazem::{gravar_texto, travar};
use crate::caminhos::Caminhos;
use roteador_nucleo::mascarar::mascarar;
use roteador_nucleo::texto::fatiar;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

/// Teto do texto guardado, em caracteres.
const LIMITE: usize = 200_000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Origem {
    /// `SubagentHandback`: é o relatório entregue.
    Entrega,
    /// Última mensagem do `SubagentStop`: só vale sem entrega.
    Parada,
}

impl Origem {
    fn cabecalho(self) -> &'static str {
        match self {
            Origem::Entrega => "<!-- roteador: entrega -->\n",
            Origem::Parada => "<!-- roteador: parada -->\n",
        }
    }
}

pub struct Bruto {
    pub texto: String,
    /// Caminho como aparece nos textos.
    pub caminho: String,
}

/// `[A-Za-z0-9_-]`, até 128: o ID vira nome de arquivo.
pub fn id_valido(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn pasta(c: &Caminhos) -> PathBuf {
    c.estado.join("relatorios").join("brutos")
}

fn arquivo(c: &Caminhos, agent_id: &str) -> Option<PathBuf> {
    id_valido(agent_id).then(|| pasta(c).join(format!("{agent_id}.md")))
}

pub fn ler(c: &Caminhos, agent_id: &str) -> Option<Bruto> {
    let arq = arquivo(c, agent_id)?;
    let conteudo = fs::read_to_string(&arq).ok()?;
    let texto = [Origem::Entrega, Origem::Parada]
        .iter()
        .find_map(|o| conteudo.strip_prefix(o.cabecalho()))
        .unwrap_or(&conteudo);
    Some(Bruto {
        texto: texto.trim_end().to_string(),
        caminho: c.relativa(&arq),
    })
}

/// Guarda o texto mascarado. A última mensagem não substitui um relatório já entregue.
pub fn guardar(c: &Caminhos, agent_id: &str, texto: &str, origem: Origem) -> io::Result<()> {
    let arq = arquivo(c, agent_id)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "agent_id inválido"))?;
    if texto.trim().is_empty() {
        return Ok(());
    }
    let _trava = travar(&pasta(c).join(".lock"), Duration::from_secs(2))?;
    let entregue =
        || fs::read_to_string(&arq).is_ok_and(|t| t.starts_with(Origem::Entrega.cabecalho()));
    if origem == Origem::Parada && entregue() {
        return Ok(());
    }
    let mascarado = mascarar(texto);
    let corpo = fatiar(&mascarado, LIMITE);
    let cortado = if corpo.len() < mascarado.len() {
        "\n\n(texto cortado pelo limite de tamanho)"
    } else {
        ""
    };
    gravar_texto(&arq, &format!("{}{corpo}{cortado}\n", origem.cabecalho()))
}
