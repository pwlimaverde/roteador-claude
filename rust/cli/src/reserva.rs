//! Reserva sem internet: escolhe a skill por palavras quando o classificador não responde.
//!
//! É menos precisa que o classificador, por isso só responde com folga clara sobre a segunda
//! colocada; na dúvida, a mensagem segue sem skill.

use roteador_nucleo::json::campo;
use roteador_nucleo::relatorio::sem_acento;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Uma palavra do nome da skill vale por estas da descrição.
const PESO_DO_NOME: f64 = 2.0;
/// Vantagem mínima sobre a segunda colocada.
const FOLGA: f64 = 1.5;
/// Palavras diferentes em comum entre a mensagem e a skill.
const MINIMO_DE_PALAVRAS: usize = 2;
/// Tamanho do radical comparado: "migração" e "migrações", "corrige" e "corrigir".
const RADICAL: usize = 6;

/// Palavras comuns, já sem acento, que não dizem nada sobre o assunto.
const VAZIAS: [&str; 44] = [
    "about", "agora", "ainda", "algum", "alguma", "antes", "aqui", "cada", "como", "criar", "deve",
    "depois", "essa", "esse", "esta", "este", "fazer", "favor", "from", "isso", "isto", "mais",
    "mesmo", "muito", "nova", "novo", "onde", "para", "pela", "pelo", "pode", "porque", "preciso",
    "quando", "quero", "qual", "sempre", "skill", "sobre", "that", "this", "todo", "usar", "with",
];

fn radicais(texto: &str) -> BTreeSet<String> {
    sem_acento(texto)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|p| p.chars().count() >= 4 && !VAZIAS.contains(p))
        .map(|p| p.chars().take(RADICAL).collect())
        .collect()
}

/// `classificador.reserva` (padrão: ligada).
pub fn ligada(config: &Value) -> bool {
    campo(campo(config, "classificador"), "reserva").as_bool() != Some(false)
}

/// A skill com mais palavras em comum com a mensagem, se vencer com folga.
pub fn escolher(texto: &str, skills: &Map<String, Value>) -> Option<String> {
    let pedido = radicais(texto);
    let candidatas: Vec<(&String, BTreeSet<String>, BTreeSet<String>)> = skills
        .iter()
        .map(|(nome, d)| (nome, radicais(nome), radicais(d.as_str().unwrap_or(""))))
        .collect();
    let mut presente: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, nome, descricao) in &candidatas {
        for p in nome.union(descricao) {
            *presente.entry(p).or_default() += 1;
        }
    }
    let total = candidatas.len() as f64;
    let mut notas: Vec<(f64, &String)> = candidatas
        .iter()
        .filter_map(|(slug, nome, descricao)| {
            let comuns: Vec<&String> = nome
                .union(descricao)
                .filter(|p| pedido.contains(*p))
                .collect();
            if comuns.len() < MINIMO_DE_PALAVRAS {
                return None;
            }
            // Palavra que está em poucas skills distingue mais.
            let nota = comuns
                .iter()
                .map(|p| {
                    let raridade =
                        (1.0 + total / presente.get(p.as_str()).map_or(1.0, |n| *n as f64)).ln();
                    raridade * if nome.contains(*p) { PESO_DO_NOME } else { 1.0 }
                })
                .sum();
            Some((nota, *slug))
        })
        .collect();
    notas.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (nota, slug) = notas.first()?;
    let folga = notas
        .get(1)
        .is_none_or(|(segunda, _)| *nota >= segunda * FOLGA);
    folga.then(|| (*slug).clone())
}

#[cfg(test)]
mod testes {
    use super::*;
    use serde_json::json;

    fn skills() -> Map<String, Value> {
        json!({
            "bug-investigation": "Investiga defeitos e erros até a causa raiz",
            "database-migration": "Cria migrações do banco Postgres com reversão",
            "test-rust": "Escreve testes em Rust",
            "test-flutter": "Escreve testes em Flutter",
        })
        .as_object()
        .cloned()
        .unwrap_or_default()
    }

    #[test]
    fn escolhe_pelas_palavras_sem_acento_e_com_plural() {
        assert_eq!(
            escolher("Escreva a MIGRACAO do banco para a coluna", &skills()).as_deref(),
            Some("database-migration")
        );
    }

    #[test]
    fn sem_folga_ou_com_uma_palavra_so_nao_escolhe() {
        assert_eq!(escolher("escreve os testes desta tela", &skills()), None);
        assert_eq!(escolher("qual banco usamos?", &skills()), None);
        assert_eq!(escolher("ok, continue", &skills()), None);
        assert_eq!(escolher("qualquer coisa", &Map::new()), None);
    }
}
