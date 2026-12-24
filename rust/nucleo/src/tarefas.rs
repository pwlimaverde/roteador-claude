//! Máquina de estados da tarefa e escolha da tarefa da mensagem: espelha `nucleo/tarefas.py`.

use crate::mascarar::mascarar;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// Estados da tarefa (o JSON usa os mesmos nomes do Python).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Estado {
    Aberta,
    EmAndamento,
    AguardandoDono,
    PausadaLimite,
    Concluida,
    Abandonada,
}

impl Estado {
    pub const TODOS: [Estado; 6] = [
        Estado::Aberta,
        Estado::EmAndamento,
        Estado::AguardandoDono,
        Estado::PausadaLimite,
        Estado::Concluida,
        Estado::Abandonada,
    ];

    pub fn nome(self) -> &'static str {
        match self {
            Estado::Aberta => "aberta",
            Estado::EmAndamento => "em_andamento",
            Estado::AguardandoDono => "aguardando_dono",
            Estado::PausadaLimite => "pausada_limite",
            Estado::Concluida => "concluida",
            Estado::Abandonada => "abandonada",
        }
    }

    pub fn de_nome(nome: &str) -> Option<Estado> {
        Estado::TODOS.into_iter().find(|e| e.nome() == nome)
    }

    pub fn final_(self) -> bool {
        matches!(self, Estado::Concluida | Estado::Abandonada)
    }
}

/// Tarefa `em_andamento` parada por mais que isso (em segundos) aparece como `aberta`.
pub const SEGUNDOS_PARA_ABRIR: i64 = 7 * 86_400;
pub const LIMITE_TITULO: usize = 80;
pub const LIMIAR_ESCOLHA: f64 = 0.6;

/// `T-AAAAMMDD-NNNN` ou `T-migr-<slug>`.
pub fn valido(id: &str) -> bool {
    // Filtro barato antes de compilar o regex (`\d` Unicode custa na partida do processo).
    if !id.starts_with("T-") {
        return false;
    }
    static RE: OnceLock<Option<regex::Regex>> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"^T-(?:\d{8}-\d{4,}|migr-[a-z0-9][a-z0-9-]{0,79})$").ok())
        .as_ref()
        .is_some_and(|r| r.is_match(id))
}

/// Transições permitidas a partir do estado gravado (texto bruto). Sem estado, ou o
/// mesmo estado, sempre vale; um estado desconhecido não transiciona (como o
/// `TRANSICOES.get(de, set())` do Python).
pub fn pode_transicionar(de: Option<&str>, para: Estado) -> bool {
    use Estado::*;
    let Some(de) = de else { return true };
    if de == para.nome() {
        return true;
    }
    match Estado::de_nome(de) {
        None => false,
        Some(Concluida) => matches!(para, EmAndamento | Abandonada),
        Some(Abandonada) => matches!(para, EmAndamento | Concluida),
        Some(_) => true,
    }
}

/// Estado efetivo: `em_andamento` sem atividade há mais de 7 dias vira `aberta`.
pub fn estado_efetivo(estado: Option<&str>, atualizada_em: Option<i64>, agora: i64) -> String {
    let estado = estado.filter(|e| !e.is_empty()).unwrap_or("aberta");
    if estado == "em_andamento" && atualizada_em.is_some_and(|t| agora - t > SEGUNDOS_PARA_ABRIR) {
        return "aberta".into();
    }
    estado.into()
}

/// Separadores de linha do `str.splitlines()` do Python.
fn separador_de_linha(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r'
            | '\x0b'
            | '\x0c'
            | '\x1c'
            | '\x1d'
            | '\x1e'
            | '\u{85}'
            | '\u{2028}'
            | '\u{2029}'
    )
}

/// Espaço para o `str.strip()` e o `\s` do Python (inclui `\x1c`–`\x1f`, que o Rust não conta).
fn espaco_python(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// Primeira linha não vazia do pedido mascarado, cortada em 80 caracteres.
pub fn titulo_de(pedido: &str) -> String {
    let mascarado = mascarar(pedido);
    let linha = mascarado
        .split(separador_de_linha)
        .map(|l| l.trim_matches(espaco_python))
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let linha = linha
        .split(espaco_python)
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if linha.chars().count() <= LIMITE_TITULO {
        return linha;
    }
    let mut corte: String = linha.chars().take(LIMITE_TITULO - 1).collect();
    corte.push('…');
    corte
}

/// Motivo da escolha da tarefa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motivo {
    Atalho,
    Falha,
    Escolha,
    Nova,
}

/// Escolha da tarefa da mensagem: atalho, tarefa corrente em falha, escolha ≥ limiar, ou nova.
pub fn escolher(
    abertas: &[String],
    escolhida: Option<&str>,
    confianca: Option<f64>,
    limiar: f64,
    forcada: Option<&str>,
    corrente_em_falha: Option<&str>,
) -> (Option<String>, Motivo, Option<f64>) {
    if let Some(f) = forcada.filter(|f| !f.is_empty()) {
        return (Some(f.into()), Motivo::Atalho, Some(1.0));
    }
    if let Some(c) = corrente_em_falha.filter(|c| !c.is_empty()) {
        return (Some(c.into()), Motivo::Falha, None);
    }
    if let (Some(e), Some(c)) = (escolhida, confianca) {
        if abertas.iter().any(|a| a == e) && c >= limiar {
            return (Some(e.into()), Motivo::Escolha, Some(c));
        }
    }
    (
        None,
        Motivo::Nova,
        if escolhida == Some("nova") {
            confianca
        } else {
            None
        },
    )
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn ids_e_transicoes() {
        assert!(valido("T-20261224-0001"));
        assert!(valido("T-migr-minha-feature"));
        assert!(!valido("T-1-2"));
        assert!(!pode_transicionar(Some("concluida"), Estado::PausadaLimite));
        assert!(pode_transicionar(Some("concluida"), Estado::Abandonada));
        assert!(pode_transicionar(
            Some("em_andamento"),
            Estado::PausadaLimite
        ));
        assert!(pode_transicionar(None, Estado::Concluida));
        assert!(pode_transicionar(Some("concluida"), Estado::Concluida));
        assert!(!pode_transicionar(Some("pausada"), Estado::Concluida));
    }

    #[test]
    fn efetivo_e_titulo() {
        assert_eq!(
            estado_efetivo(Some("em_andamento"), Some(0), 8 * 86_400),
            "aberta"
        );
        assert_eq!(
            estado_efetivo(Some("em_andamento"), Some(0), 86_400),
            "em_andamento"
        );
        assert_eq!(
            titulo_de("\n  token=abc  segredo\nsegunda"),
            "token=<segredo> segredo"
        );
        // Palavras curtas: uma sequência longa sem espaço seria mascarada como token.
        assert_eq!(titulo_de(&"ab ".repeat(100)).chars().count(), LIMITE_TITULO);
        assert!(titulo_de(&"ab ".repeat(100)).ends_with('…'));
        assert_eq!(titulo_de("corrige o bug\rdetalhes"), "corrige o bug");
        assert_eq!(titulo_de("um\u{2028}dois"), "um");
    }

    #[test]
    fn escolha() {
        let abertas = vec!["T-20261224-0001".to_string()];
        assert_eq!(
            escolher(
                &abertas,
                Some("T-20261224-0001"),
                Some(0.8),
                0.6,
                None,
                None
            )
            .1,
            Motivo::Escolha
        );
        assert_eq!(
            escolher(
                &abertas,
                Some("T-20261224-0001"),
                Some(0.5),
                0.6,
                None,
                None
            )
            .1,
            Motivo::Nova
        );
        assert_eq!(
            escolher(&abertas, None, None, 0.6, Some("T-x"), None).1,
            Motivo::Atalho
        );
    }
}
