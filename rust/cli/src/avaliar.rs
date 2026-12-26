//! Calibração (`roteador avaliar`): roda casos com o classificador real, como o gancho faz, e
//! compara nível, skill e continuação com o esperado. Não injeta nada nem grava no log.

use crate::caminhos::{raiz_plugin, Caminhos};
use crate::classificador::{self, Erro};
use crate::{catalogo, roteador, selecao};
use roteador_nucleo::json::{campo, numero};
use roteador_nucleo::mascarar::mascarar;
use roteador_nucleo::politica::{self, ORDEM};
use serde_json::{json, Map, Value};
use std::path::PathBuf;

const ANTERIOR_NIVEL: &str = "dificil";
const ANTERIOR_SKILL: &str = "bug-investigation";

/// Tarefa anterior sintética para os casos de continuação.
fn tarefa_anterior() -> Value {
    json!({
        "mensagem": "o worker está processando a mesma mensagem duas vezes, descobre por quê",
        "nivel_final": ANTERIOR_NIVEL,
        "especialista": "Backend Specialist",
        "skill": ANTERIOR_SKILL,
    })
}

fn p95(valores: &[u64]) -> u64 {
    let mut v = valores.to_vec();
    v.sort_unstable();
    let i = (v.len() * 95).div_ceil(100).saturating_sub(1);
    v.get(i).copied().unwrap_or(0)
}

#[derive(Default)]
struct Placar {
    /// (esperado, decidido), como posições em `ORDEM`.
    niveis: Vec<(usize, usize)>,
    skill_ok: usize,
    falso_positivo: usize,
    falso_negativo: usize,
    trocada: usize,
    continuacao: (usize, usize),
}

impl Placar {
    /// Compara um caso com a decisão; devolve se nível e skill bateram.
    fn somar(&mut self, caso: &Value, d: &Map<String, Value>) -> bool {
        let continuacao = campo(caso, "continuacao").as_bool();
        let nivel = campo(caso, "nivel").as_str().unwrap_or(ANTERIOR_NIVEL);
        let skill = campo(caso, "skill")
            .as_str()
            .or((continuacao == Some(true)).then_some(ANTERIOR_SKILL));
        let decidido = d.get("nivel_final").and_then(Value::as_str).unwrap_or("");
        let posicao = |n: &str| ORDEM.iter().position(|o| *o == n);
        if let (Some(e), Some(o)) = (posicao(nivel), posicao(decidido)) {
            self.niveis.push((e, o));
        }
        let obtida = d.get("skill").and_then(Value::as_str);
        match (skill, obtida) {
            (e, o) if e == o => self.skill_ok += 1,
            (None, _) => self.falso_positivo += 1,
            (_, None) => self.falso_negativo += 1,
            _ => self.trocada += 1,
        }
        if let Some(esperada) = continuacao {
            self.continuacao.1 += 1;
            if d.get("retomar").and_then(Value::as_bool) == Some(esperada) {
                self.continuacao.0 += 1;
            }
        }
        nivel == decidido && skill == obtida
    }

    fn imprimir(&self, total: usize) {
        println!("\nMatriz de nível (linha = esperado, coluna = decidido):");
        let colunas: String = ORDEM.iter().map(|n| format!("{n:>9}")).collect();
        println!("{:>9}{colunas}", "");
        for (e, nome) in ORDEM.iter().enumerate() {
            let linha: String = (0..ORDEM.len())
                .map(|o| {
                    let n = self.niveis.iter().filter(|p| **p == (e, o)).count();
                    format!("{n:>9}")
                })
                .collect();
            println!("{nome:>9}{linha}");
        }
        let certos = self.niveis.iter().filter(|(e, o)| e == o).count();
        let abaixo = self.niveis.iter().filter(|(e, o)| o < e).count();
        println!("acerto de nível: {certos}/{total} · decidido ABAIXO do esperado: {abaixo}");
        println!(
            "skill: acerto {}/{total} · falso positivo {} · falso negativo {} · trocada {}",
            self.skill_ok, self.falso_positivo, self.falso_negativo, self.trocada
        );
        println!("continuação: {}/{}", self.continuacao.0, self.continuacao.1);
    }
}

pub fn comando(c: &Caminhos, config: &Value, casos: Option<PathBuf>) -> i32 {
    if let Some(falta) = crate::segredos::falta(c, config) {
        eprintln!("erro: {falta}");
        return 1;
    }
    let Some(arquivo) =
        casos.or_else(|| raiz_plugin().map(|r| r.join("corpus").join("avaliar_casos.json")))
    else {
        eprintln!("uso: roteador avaliar <casos.json>");
        return 2;
    };
    let lidos = std::fs::read_to_string(&arquivo)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let casos = match lidos {
        Some(Value::Array(l)) if !l.is_empty() => l,
        _ => {
            eprintln!("erro: sem casos legíveis em {}", arquivo.display());
            return 1;
        }
    };
    let cat = catalogo::catalogo(c, config, None);
    let skills = campo(&cat, "skills")
        .as_object()
        .cloned()
        .unwrap_or_default();
    let elegiveis = roteador::skills_elegiveis(config, &skills);
    let motor = classificador::escolher(config);
    let mut placar = Placar::default();
    let (mut latencias, mut falhas) = (Vec::new(), 0);
    for caso in &casos {
        let mensagem = campo(caso, "mensagem").as_str().unwrap_or("");
        let anterior = campo(caso, "continuacao")
            .is_boolean()
            .then(tarefa_anterior);
        let mut estado =
            json!({"mensagem": mascarar(mensagem), "projeto": campo(config, "projeto")});
        if let Some(a) = &anterior {
            estado["tarefa_anterior"] = json!({"mensagem": a["mensagem"], "nivel": a["nivel_final"],
                "especialista": a["especialista"], "skill": a["skill"]});
        }
        let perguntas =
            roteador::montar_perguntas(c, config, &cat, &elegiveis, anterior.as_ref(), &[]);
        let (respostas, ms) = match selecao::perguntar(
            motor.as_ref(),
            config,
            &cat,
            &elegiveis,
            &estado,
            &perguntas,
            selecao::prazo(std::time::Instant::now()),
        ) {
            Ok(r) => r,
            Err(e) => {
                let motivo = match e {
                    Erro::Falha(m) => m,
                    Erro::Interno(m) => m.to_string(),
                };
                println!("FALHA ({motivo}): {mensagem}");
                falhas += 1;
                continue;
            }
        };
        latencias.push(ms.as_u64().unwrap_or(0));
        let entrada = politica::Entrada {
            texto: mensagem,
            anterior: anterior.as_ref(),
            nivel_forcado: None,
            skill_forcada: None,
            fase_skill: None,
        };
        let d = politica::decidir(config, &Value::Object(respostas), &entrada);
        let marca = if placar.somar(caso, &d) { "ok" } else { "XX" };
        let s = |k: &str| d.get(k).and_then(Value::as_str).unwrap_or("—").to_string();
        let n = |k: &str| d.get(k).and_then(numero).unwrap_or(0.0);
        println!(
            "{marca} nível {}→{} ({:.2}, risco {:.2}) | skill {}→{} ({:.2}, encaixe {}){} | {}",
            campo(caso, "nivel").as_str().unwrap_or(ANTERIOR_NIVEL),
            s("nivel_final"),
            n("nivel_confianca"),
            n("risco"),
            campo(caso, "skill").as_str().unwrap_or("—"),
            s("skill"),
            n("skill_chance"),
            d.get("skill_encaixe")
                .and_then(numero)
                .map_or_else(|| "—".to_string(), |e| format!("{e:.2}")),
            d.get("continuacao")
                .and_then(numero)
                .map_or_else(String::new, |x| format!(" | continua {x:.2}")),
            mensagem.chars().take(60).collect::<String>()
        );
    }
    placar.imprimir(latencias.len());
    let media = latencias.iter().sum::<u64>() / (latencias.len().max(1) as u64);
    println!(
        "latência do classificador: média {media} ms · p95 {} ms",
        p95(&latencias)
    );
    if falhas > 0 {
        println!("{falhas} caso(s) sem resposta do classificador");
    }
    i32::from(falhas > 0)
}

#[cfg(test)]
mod testes {
    use super::*;

    fn decisao(nivel: &str, skill: Value, retomar: bool) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("nivel_final".into(), json!(nivel));
        m.insert("skill".into(), skill);
        m.insert("retomar".into(), json!(retomar));
        m
    }

    #[test]
    fn placar_soma_cada_tipo_de_erro() {
        let mut p = Placar::default();
        let caso = json!({"nivel": "rotina", "skill": "a"});
        assert!(p.somar(&caso, &decisao("rotina", json!("a"), false)));
        assert!(!p.somar(&caso, &decisao("simples", json!("b"), false)));
        assert!(!p.somar(&caso, &decisao("rotina", Value::Null, false)));
        assert!(!p.somar(
            &json!({"nivel": "rotina", "skill": null}),
            &decisao("rotina", json!("a"), false)
        ));
        // Continuação sem skill própria espera a da tarefa anterior.
        let segue = json!({"nivel": null, "skill": null, "continuacao": true});
        assert!(p.somar(
            &segue,
            &decisao(ANTERIOR_NIVEL, json!(ANTERIOR_SKILL), true)
        ));
        assert_eq!(
            (p.skill_ok, p.trocada, p.falso_negativo, p.falso_positivo),
            (2, 1, 1, 1)
        );
        assert_eq!(p.continuacao, (1, 1));
    }

    #[test]
    fn percentil() {
        assert_eq!(p95(&[]), 0);
        assert_eq!(p95(&[7]), 7);
        assert_eq!(p95(&(1..=100).collect::<Vec<_>>()), 95);
    }
}
