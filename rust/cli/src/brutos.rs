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
    /// Última mensagem do `SubagentStop`: só vale sem entrega na mesma execução. `repetida`
    /// (`stop_hook_active`) é outra parada da mesma execução.
    Parada { repetida: bool },
}

const ENTREGA: &str = "<!-- roteador: entrega -->\n";
/// A execução que entregou já parou; a próxima parada é de uma continuação (SendMessage).
const ENCERRADA: &str = "<!-- roteador: entrega encerrada -->\n";
const PARADA: &str = "<!-- roteador: parada -->\n";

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
    let texto = [ENTREGA, ENCERRADA, PARADA]
        .iter()
        .find_map(|c| conteudo.strip_prefix(c))
        .unwrap_or(&conteudo);
    Some(Bruto {
        texto: texto.trim_end().to_string(),
        caminho: c.relativa(&arq),
    })
}

/// Guarda o texto mascarado. A última mensagem não substitui o relatório entregue na mesma
/// execução; numa continuação do subagente, vale o texto novo.
pub fn guardar(c: &Caminhos, agent_id: &str, texto: &str, origem: Origem) -> io::Result<()> {
    let arq = arquivo(c, agent_id)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "agent_id inválido"))?;
    let vazio = texto.trim().is_empty();
    if vazio && origem == Origem::Entrega {
        return Ok(());
    }
    let _trava = travar(&pasta(c).join(".lock"), Duration::from_secs(2))?;
    let atual = fs::read_to_string(&arq).unwrap_or_default();
    let mut cabecalho = ENTREGA;
    if let Origem::Parada { repetida } = origem {
        if let Some(corpo) = atual.strip_prefix(ENTREGA) {
            return gravar_texto(&arq, &format!("{ENCERRADA}{corpo}"));
        }
        if vazio || (repetida && atual.starts_with(ENCERRADA)) {
            return Ok(());
        }
        cabecalho = PARADA;
    }
    let mascarado = mascarar(texto);
    let corpo = fatiar(&mascarado, LIMITE);
    let cortado = if corpo.len() < mascarado.len() {
        "\n\n(texto cortado pelo limite de tamanho)"
    } else {
        ""
    };
    let novo = format!("{corpo}{cortado}\n");
    // Ordem vista no Claude Code 2.1.358: a parada vem antes da entrega e já traz o mesmo texto.
    if origem == Origem::Entrega && atual.strip_prefix(PARADA) == Some(novo.as_str()) {
        cabecalho = ENCERRADA;
    }
    gravar_texto(&arq, &format!("{cabecalho}{novo}"))
}
