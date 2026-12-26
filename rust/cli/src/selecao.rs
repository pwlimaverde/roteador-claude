//! Pergunta da skill ao classificador em duas etapas, para bibliotecas de qualquer tamanho.
//!
//! 1. Todas as skills numa pergunta de escolha, com a descrição encurtada. Vai junto com as
//!    outras perguntas da mensagem.
//! 2. Só as finalistas, com a descrição completa e o começo do `SKILL.md`, e uma pergunta de
//!    sim ou não por finalista ("ela faz o que foi pedido?"). Todas podem ser reprovadas.
//!
//! Segue o guia do TypeSafe (docs.typesafe.ai/cookbooks/skill_suggestion). Se a segunda etapa
//! falhar, vale a resposta da primeira.

use crate::catalogo::trecho;
use crate::classificador::{Classificador, Resultado};
use roteador_nucleo::json::{campo, numero};
use roteador_nucleo::texto::fatiar;
use serde_json::{json, Map, Value};
use std::path::Path;
use std::time::{Duration, Instant};

/// Uma pergunta de escolha aceita 255 opções; uma delas é `nenhuma`.
const OPCOES: usize = 254;
/// Caracteres de descrições por pergunta e no pedido todo. O modelo aceita 32 mil tokens por
/// pergunta e 64 mil por pedido; a folga cobre idiomas com mais tokens por caractere.
const POR_PERGUNTA: usize = 50_000;
const POR_PEDIDO: usize = 90_000;
const DESCRICAO: usize = 400;
/// Descrição mínima que ainda distingue uma skill.
const DESCRICAO_MIN: usize = 40;

/// Até quando, desde o início do gancho, as duas consultas podem ir. O Claude Code mata o gancho
/// aos 12 s (`hooks.json`), e aí nada seria injetado nem registrado: a outra metade cobre as
/// gravações, que esperam travas de outras sessões.
const PRAZO_TOTAL: Duration = Duration::from_secs(6);
/// Com menos que isto sobrando, a releitura nem começa.
const PRAZO_MINIMO: Duration = Duration::from_millis(800);

const FINALISTAS: usize = 3;
/// Chance mínima, na primeira etapa, para uma skill ser relida.
const CHANCE_FINALISTA: f64 = 0.02;
/// Chance somada das finalistas abaixo da qual nem vale reler.
const CHANCE_RELEITURA: f64 = 0.15;
const DESCRICAO_COMPLETA: usize = 1500;
const TRECHO: usize = 700;

pub fn nome_do_lote(i: usize) -> String {
    if i == 0 {
        "skill".into()
    } else {
        format!("skill_{}", i + 1)
    }
}

pub fn pergunta_de_skill(nome: &str) -> bool {
    nome == "skill" || nome.starts_with("skill_")
}

/// Divide as skills em perguntas que cabem nos limites: (skills, caracteres por descrição).
pub fn lotes(skills: &Map<String, Value>) -> Vec<(Map<String, Value>, usize)> {
    if skills.is_empty() {
        return Vec::new();
    }
    let itens: Vec<(&String, &Value)> = skills.iter().collect();
    itens
        .chunks(OPCOES)
        .take(POR_PEDIDO / (OPCOES * DESCRICAO_MIN))
        .map(|lote| {
            let limite = DESCRICAO
                .min(POR_PEDIDO / skills.len())
                .min(POR_PERGUNTA / lote.len())
                .max(DESCRICAO_MIN);
            let lote = lote
                .iter()
                .map(|(k, v)| ((*k).clone(), (*v).clone()))
                .collect();
            (lote, limite)
        })
        .collect()
}

/// Agentes numa pergunta só: os primeiros até o limite, sempre com o `general-purpose`.
pub fn agentes(todos: &Map<String, Value>) -> Map<String, Value> {
    const GERAL: &str = "general-purpose";
    let mut saida: Map<String, Value> = todos
        .iter()
        .filter(|(k, _)| k.as_str() != GERAL)
        .take(99)
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if let Some(g) = todos.get(GERAL) {
        saida.insert(GERAL.into(), g.clone());
    }
    saida
}

/// Agentes que não cabem na pergunta.
pub fn agentes_cortados(todos: &Map<String, Value>) -> Vec<String> {
    let dentro = agentes(todos);
    todos
        .keys()
        .filter(|k| !dentro.contains_key(*k))
        .cloned()
        .collect()
}

/// Skills que não cabem em nenhum lote.
pub fn skills_cortadas(skills: &Map<String, Value>) -> Vec<String> {
    let dentro: usize = lotes(skills).iter().map(|(l, _)| l.len()).sum();
    skills.keys().skip(dentro).cloned().collect()
}

/// Skill da primeira etapa que será relida.
struct Finalista {
    nome: String,
    chance: f64,
    /// Chance de `nenhuma` na pergunta em que ela estava.
    nenhuma: f64,
}

fn chances(resposta: &Value) -> Vec<(String, f64)> {
    campo(resposta, "probabilities")
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| k.as_str() != "nenhuma")
        .filter_map(|(k, v)| Some((k.clone(), numero(v)?)))
        .collect()
}

/// Junta os lotes em `skill`: fica a resposta com a skill de maior chance. Devolve as
/// finalistas, da maior para a menor chance.
fn juntar(respostas: &mut Map<String, Value>) -> Vec<Finalista> {
    let nomes: Vec<String> = respostas
        .keys()
        .filter(|k| pergunta_de_skill(k))
        .cloned()
        .collect();
    let mut todas = Vec::new();
    let mut melhor: Option<(f64, Value)> = None;
    for nome in nomes {
        let Some(r) = respostas.shift_remove(&nome) else {
            continue;
        };
        let dela = chances(&r);
        let nenhuma = numero(campo(campo(&r, "probabilities"), "nenhuma")).unwrap_or(0.0);
        let topo = dela.iter().map(|x| x.1).fold(0.0, f64::max);
        if melhor.as_ref().is_none_or(|(m, _)| topo > *m) {
            melhor = Some((topo, r));
        }
        todas.extend(dela.into_iter().map(|(nome, chance)| Finalista {
            nome,
            chance,
            nenhuma,
        }));
    }
    if let Some((_, r)) = melhor {
        respostas.insert("skill".into(), r);
    }
    todas.sort_by(|a, b| b.chance.total_cmp(&a.chance));
    todas.retain(|f| f.chance >= CHANCE_FINALISTA);
    todas.truncate(FINALISTAS);
    todas
}

fn perguntas_finais(
    config: &Value,
    cat: &Value,
    elegiveis: &Map<String, Value>,
    finalistas: &[Finalista],
) -> Map<String, Value> {
    let enviar_trecho = campo(campo(config, "catalogo"), "enviar_trecho").as_bool() != Some(false);
    let mut criterios = Map::new();
    let mut p = Map::new();
    for (i, Finalista { nome, .. }) in finalistas.iter().enumerate() {
        let descricao = elegiveis.get(nome).and_then(Value::as_str).unwrap_or("");
        let descricao = fatiar(descricao, DESCRICAO_COMPLETA);
        let corpo = campo(campo(campo(cat, "locais_skills"), nome), "caminho")
            .as_str()
            .filter(|_| enviar_trecho)
            .map(|c| trecho(Path::new(c), TRECHO))
            .filter(|t| !t.is_empty());
        let texto = match corpo {
            Some(corpo) => format!("{descricao} — {corpo}"),
            None if descricao.is_empty() => nome.clone(),
            None => descricao.to_string(),
        };
        criterios.insert(nome.clone(), json!(texto));
        p.insert(format!("encaixe_{i}"), json!({
            "type": "noul",
            "instructions": format!(
                "Does the skill '{nome}' do the specific thing that `mensagem` asks for? \
                 It is described as: {descricao}"),
            "criteria": {
                "true": "The user asks to carry out the activity this skill describes",
                "false": "The skill is only on a related topic, or the user asks a question, wants an explanation or a small edit that needs no written procedure",
            },
        }));
    }
    if finalistas.len() > 1 {
        p.insert("final".into(), json!({
            "type": "choice",
            "instructions": "Exactly one of these skills is the right one to guide the work requested in `mensagem`. Which one? Read what each actually does, not just its name.",
            "criteria": criterios,
        }));
    }
    p
}

/// Tempo que resta para as consultas de um gancho começado em `inicio`.
pub fn prazo(inicio: Instant) -> Duration {
    PRAZO_TOTAL.saturating_sub(inicio.elapsed())
}

/// Faz as perguntas da mensagem e relê as finalistas da skill.
pub fn perguntar(
    motor: &dyn Classificador,
    config: &Value,
    cat: &Value,
    elegiveis: &Map<String, Value>,
    estado: &Value,
    perguntas: &Map<String, Value>,
    prazo: Duration,
) -> Resultado {
    let inicio = Instant::now();
    let (mut respostas, ms) = motor.classificar(estado, perguntas, prazo)?;
    if !respostas.keys().any(|k| pergunta_de_skill(k)) {
        return Ok((respostas, ms));
    }
    let finalistas = juntar(&mut respostas);
    let soma: f64 = finalistas.iter().map(|x| x.chance).sum();
    let resta = prazo.saturating_sub(inicio.elapsed());
    if soma < CHANCE_RELEITURA || resta < PRAZO_MINIMO {
        return Ok((respostas, ms));
    }
    let finais = perguntas_finais(config, cat, elegiveis, &finalistas);
    let Ok((r, ms2)) = motor.classificar(estado, &finais, resta) else {
        return Ok((respostas, ms));
    };
    if let Some(skill) = decidir_final(&finalistas, &r) {
        respostas.insert("skill".into(), skill);
    }
    let total = ms.as_u64().unwrap_or(0) + ms2.as_u64().unwrap_or(0);
    Ok((respostas, json!(total)))
}

/// Resposta final da skill: a finalista com a maior soma das chances nas duas etapas, com o
/// encaixe dela e o que a primeira etapa disse (a política usa os três para aceitar ou não).
fn decidir_final(finalistas: &[Finalista], releitura: &Map<String, Value>) -> Option<Value> {
    let depois = releitura.get("final").map(chances).unwrap_or_default();
    if finalistas.len() > 1 && depois.is_empty() {
        return None;
    }
    let soma = |f: &Finalista| {
        f.chance
            + depois
                .iter()
                .find(|(n, _)| *n == f.nome)
                .map_or(0.0, |x| x.1)
    };
    let mut melhor = 0;
    for (i, f) in finalistas.iter().enumerate() {
        if soma(f) > soma(&finalistas[melhor]) {
            melhor = i;
        }
    }
    let Finalista {
        nome,
        chance,
        nenhuma,
    } = finalistas.get(melhor)?;
    let encaixe = numero(campo(releitura.get(&format!("encaixe_{melhor}"))?, "noul"))?;
    let mut skill = releitura
        .get("final")
        .cloned()
        .unwrap_or_else(|| json!({"probabilities": {nome.as_str(): chance}}));
    skill["choice"] = json!(nome);
    skill["encaixe"] = json!(encaixe);
    skill["chance_inicial"] = json!(chance);
    skill["chance_nenhuma"] = json!(nenhuma);
    Some(skill)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod testes {
    use super::*;
    use crate::classificador::Erro;
    use std::cell::RefCell;

    /// Responde cada etapa com o próximo valor e guarda as perguntas recebidas.
    struct Falso(RefCell<Vec<Value>>, RefCell<Vec<Map<String, Value>>>);

    impl Classificador for Falso {
        fn classificar(&self, _: &Value, perguntas: &Map<String, Value>, _: Duration) -> Resultado {
            self.1.borrow_mut().push(perguntas.clone());
            match self.0.borrow_mut().remove(0) {
                Value::Object(m) => Ok((m, json!(10))),
                _ => Err(Erro::Falha("timeout".into())),
            }
        }
    }

    fn rodar(etapas: Vec<Value>) -> (Map<String, Value>, Vec<Map<String, Value>>, Value) {
        let falso = Falso(RefCell::new(etapas), RefCell::default());
        let skills = json!({"a": "faz A", "b": "faz B"});
        let (r, ms) = perguntar(
            &falso,
            &json!({}),
            &json!({}),
            skills.as_object().unwrap(),
            &json!({"mensagem": "x"}),
            json!({"skill": {}}).as_object().unwrap(),
            PRAZO_TOTAL,
        )
        .unwrap();
        (r, falso.1.into_inner(), ms)
    }

    fn primeira(a: f64, b: f64, nenhuma: f64) -> Value {
        json!({"skill": {"choice": "a", "confidence": 0.9,
                         "probabilities": {"a": a, "b": b, "nenhuma": nenhuma}}})
    }

    #[test]
    fn releitura_troca_a_escolhida() {
        let (r, perguntas, ms) = rodar(vec![
            primeira(0.55, 0.4, 0.05),
            json!({"final": {"choice": "b", "probabilities": {"a": 0.1, "b": 0.9}},
                   "encaixe_0": {"noul": 0.2}, "encaixe_1": {"noul": 0.95}}),
        ]);
        assert_eq!(r["skill"]["choice"], "b");
        assert_eq!(r["skill"]["encaixe"], 0.95);
        assert_eq!(r["skill"]["chance_inicial"], 0.4);
        assert_eq!(ms, 20);
        assert_eq!(perguntas[1].len(), 3);
    }

    #[test]
    fn releitura_dispensada_ou_com_falha_mantem_a_primeira() {
        let (r, perguntas, _) = rodar(vec![primeira(0.05, 0.05, 0.9)]);
        assert_eq!(perguntas.len(), 1);
        assert!(r["skill"].get("encaixe").is_none());
        let (r, perguntas, _) = rodar(vec![primeira(0.9, 0.05, 0.05), Value::Null]);
        assert_eq!(perguntas.len(), 2);
        assert_eq!(r["skill"]["choice"], "a");
        assert!(r["skill"].get("encaixe").is_none());
        // Resposta incompleta também não conta.
        let (r, _, _) = rodar(vec![primeira(0.9, 0.05, 0.05), json!({})]);
        assert!(r["skill"].get("encaixe").is_none());
    }

    #[test]
    fn nenhuma_vem_do_lote_da_vencedora() {
        let (r, _, _) = rodar(vec![
            json!({"skill": {"probabilities": {"a": 0.48, "nenhuma": 0.52}},
                   "skill_2": {"probabilities": {"b": 0.4, "nenhuma": 0.1}}}),
            json!({"final": {"choice": "b", "probabilities": {"a": 0.05, "b": 0.95}},
                   "encaixe_0": {"noul": 0.1}, "encaixe_1": {"noul": 0.95}}),
        ]);
        assert_eq!(r["skill"]["choice"], "b");
        assert_eq!(r["skill"]["chance_nenhuma"], 0.1);
    }

    #[test]
    fn sem_tempo_a_releitura_nao_comeca() {
        let falso = Falso(
            RefCell::new(vec![primeira(0.9, 0.05, 0.05)]),
            RefCell::default(),
        );
        let (r, _) = perguntar(
            &falso,
            &json!({}),
            &json!({}),
            &Map::new(),
            &json!({}),
            json!({"skill": {}}).as_object().unwrap(),
            Duration::from_millis(500),
        )
        .unwrap();
        assert_eq!(falso.1.borrow().len(), 1);
        assert_eq!(r["skill"]["choice"], "a");
    }

    #[test]
    fn biblioteca_grande_vira_lotes_dentro_dos_limites() {
        for total in [1usize, 48, 254, 255, 700, 3000] {
            let skills: Map<String, Value> = (0..total)
                .map(|i| (format!("s{i}"), json!("d".repeat(900))))
                .collect();
            let l = lotes(&skills);
            assert!(l.iter().all(|(m, _)| m.len() <= OPCOES));
            assert!(l.iter().all(|(m, n)| m.len() * n <= POR_PERGUNTA));
            assert!(l.iter().map(|(m, n)| m.len() * n).sum::<usize>() <= POR_PEDIDO);
            if total <= 700 {
                assert_eq!(l.iter().map(|(m, _)| m.len()).sum::<usize>(), total);
            }
        }
        let muitas: Map<String, Value> = (0..3000).map(|i| (format!("s{i}"), json!("d"))).collect();
        assert_eq!(skills_cortadas(&muitas).len(), 3000 - 8 * OPCOES);
        let mut r = json!({
            "skill": {"choice": "nenhuma", "probabilities": {"a": 0.1, "nenhuma": 0.9}},
            "skill_2": {"choice": "b", "probabilities": {"b": 0.8, "nenhuma": 0.2}},
            "continuacao": {"noul": 0.1},
        })
        .as_object()
        .cloned()
        .unwrap();
        let f = juntar(&mut r);
        assert_eq!((f[0].nome.as_str(), f[0].nenhuma), ("b", 0.2));
        assert_eq!(r["skill"]["choice"], "b");
        assert!(!r.contains_key("skill_2") && r.contains_key("continuacao"));
    }
}
