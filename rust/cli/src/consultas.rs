//! Consultas que só leem: `mapa`, `porque` e `avaliar --sombra`.

use crate::caminhos::Caminhos;
use crate::gastos;
use crate::relogio::{agora, hora_local};
use roteador_nucleo::json::{campo, numero, objeto};
use roteador_nucleo::mapa::{self, Linguagem};
use roteador_nucleo::politica::ENCAIXE_SKILL_MIN;
use roteador_nucleo::tempo::ler_iso;
use roteador_nucleo::texto::cortar;
use serde_json::Value;
use std::path::Path;

/// `roteador mapa <arquivo>`: declarações e linhas, para ler só o trecho necessário.
pub fn mapa(arquivo: &Path) -> i32 {
    let ext = arquivo.extension().and_then(|x| x.to_str()).unwrap_or("");
    let Some(linguagem) = Linguagem::da_extensao(ext) else {
        eprintln!("erro: o mapa cobre Rust, Python, Dart e TypeScript/JavaScript; leia este arquivo direto");
        return 1;
    };
    let codigo = match std::fs::read(arquivo) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) => {
            eprintln!(
                "erro: não foi possível ler {}: {}",
                arquivo.display(),
                crate::armazem::nome_do_erro(&e)
            );
            return 1;
        }
    };
    println!("{} ({} linhas)", arquivo.display(), codigo.lines().count());
    for i in mapa::esqueleto(&codigo, linguagem) {
        println!(
            "{:>5}-{:<5} {}{}",
            i.linha,
            i.fim,
            "  ".repeat(i.nivel),
            i.texto
        );
    }
    0
}

fn nota(v: &Value) -> String {
    numero(v).map_or_else(|| "?".into(), |n| format!("{n:.2}"))
}

/// Etapa em que a skill saiu (ou entrou) nesta decisão.
fn explicar(d: &Value, skill: &str, encaixe_min: f64) -> String {
    let t = |k: &str| campo(d, k).as_str().unwrap_or("");
    if t("skill") == skill {
        return format!("indicada (motivo: {})", t("skill_motivo"));
    }
    if !t("falha").is_empty() {
        return format!("o classificador não respondeu ({})", t("falha"));
    }
    if !t("skill").is_empty() && t("skill_motivo") != "jev" {
        return format!(
            "não foi avaliada: `{}` entrou por {}",
            t("skill"),
            t("skill_motivo")
        );
    }
    if campo(d, "skill_candidata").is_null() {
        let atalho = t("atalho");
        return if atalho.is_empty() {
            "não houve pergunta de skill".into()
        } else {
            format!("não houve pergunta de skill (atalho: {atalho})")
        };
    }
    if t("skill_candidata") == skill {
        return match numero(campo(d, "skill_encaixe")) {
            Some(e) => format!(
                "venceu a escolha (chance {}), mas foi reprovada na releitura: encaixe {e:.2}, mínimo {encaixe_min:.2}",
                nota(campo(d, "skill_chance"))
            ),
            None => format!(
                "venceu a escolha, mas abaixo do mínimo: chance {}, confiança {}",
                nota(campo(d, "skill_chance")),
                nota(campo(d, "skill_confianca"))
            ),
        };
    }
    let vencedora = format!(
        "`{}` ({})",
        t("skill_candidata"),
        nota(campo(d, "skill_chance"))
    );
    if t("skill_segunda") == skill {
        return format!(
            "ficou em segundo, com {}; venceu {vencedora}",
            nota(campo(d, "skill_segunda_chance"))
        );
    }
    format!("fora das duas primeiras; venceu {vencedora}")
}

/// `roteador porque <skill>`: a etapa e a nota nas últimas decisões.
pub fn porque(c: &Caminhos, config: &Value, skill: &str, ultimas: usize) -> i32 {
    let skill = skill.trim_start_matches(['$', '/']);
    let cat = crate::catalogo::catalogo(c, config, None);
    let skills = objeto(campo(&cat, "skills"));
    let elegiveis = crate::roteador::skills_elegiveis(config, &skills);
    let omitida = campo(campo(&cat, "skills_omitidas"), skill);
    if !omitida.is_null() {
        println!(
            "{skill}: não é oferecida ao classificador ({})",
            campo(omitida, "motivo").as_str().unwrap_or("omitida")
        );
    } else if !skills.contains_key(skill) {
        println!("{skill}: não está no catálogo (veja `roteador catalogo`)");
    } else if !elegiveis.contains_key(skill) {
        println!("{skill}: fora do classificador pela configuração");
    } else if crate::selecao::skills_cortadas(&elegiveis).contains(&skill.to_string()) {
        println!("{skill}: cortada pelo limite do classificador");
    } else {
        println!("{skill}: oferecida ao classificador");
    }
    let minimo =
        numero(campo(campo(config, "limiares"), "encaixe_skill_min")).unwrap_or(ENCAIXE_SKILL_MIN);
    let decisoes: Vec<Value> = gastos::decisoes(c)
        .into_iter()
        .filter(|d| {
            !matches!(
                campo(d, "atalho").as_str(),
                Some("retorno_interno" | "off" | "direto" | "comando")
            )
        })
        .collect();
    if decisoes.is_empty() {
        println!("nenhuma decisão registrada");
        return 0;
    }
    println!("últimas decisões:");
    for d in decisoes.iter().rev().take(ultimas) {
        let em = campo(d, "horario").as_str().and_then(ler_iso);
        println!(
            "  {} \"{}\"\n    {}",
            hora_local(em),
            cortar(campo(d, "mensagem").as_str().unwrap_or(""), 60),
            explicar(d, skill, minimo)
        );
    }
    0
}

#[derive(Default)]
struct Placar {
    total: usize,
    igual: usize,
    diferente: usize,
    so_roteador: usize,
    so_claude: usize,
    nenhuma: usize,
    modelo_igual: usize,
    modelo_comparado: usize,
}

/// `avaliar --sombra`: o que o roteador decidiu em silêncio contra o que a sessão usou até a
/// mensagem seguinte.
pub fn sombra(c: &Caminhos, dias: u32) -> i32 {
    let desde = agora() - i64::from(dias) * 86_400;
    let decisoes: Vec<(i64, Value)> = gastos::decisoes(c)
        .into_iter()
        .filter_map(|d| Some((campo(&d, "horario").as_str().and_then(ler_iso)?, d)))
        .filter(|(em, _)| *em >= desde)
        .collect();
    let respostas = gastos::respostas(c, Some(&c.projeto), desde);
    let mut p = Placar::default();
    for (i, (em, d)) in decisoes.iter().enumerate() {
        if campo(d, "modo") != "sombra" || campo(d, "injetado") != "sombra" {
            continue;
        }
        let sessao = campo(d, "session_id");
        let ate = decisoes[i + 1..]
            .iter()
            .find(|(_, x)| campo(x, "session_id") == sessao)
            .map_or(i64::MAX, |(em, _)| *em);
        let usadas: Vec<&gastos::Resposta> = respostas
            .iter()
            .filter(|r| Some(r.sessao.as_str()) == sessao.as_str() && r.em >= *em && r.em < ate)
            .collect();
        if usadas.is_empty() {
            continue;
        }
        p.total += 1;
        let skills: Vec<&str> = usadas
            .iter()
            .flat_map(|r| r.skills.iter().map(String::as_str))
            .collect();
        match campo(d, "skill").as_str().filter(|s| !s.is_empty()) {
            Some(s) if skills.contains(&s) => p.igual += 1,
            Some(_) if skills.is_empty() => p.so_roteador += 1,
            Some(_) => p.diferente += 1,
            None if skills.is_empty() => p.nenhuma += 1,
            None => p.so_claude += 1,
        }
        if let Some(m) = campo(d, "modelo").as_str() {
            p.modelo_comparado += 1;
            p.modelo_igual += usize::from(usadas.iter().any(|r| r.modelo.contains(m)));
        }
    }
    if p.total == 0 {
        println!("nenhuma decisão em modo sombra com resposta nos últimos {dias} dias (ligue com `roteador modo sombra`)");
        return 0;
    }
    println!(
        "modo sombra, últimos {dias} dias: {} mensagens comparadas\n\
         skill igual à usada: {}\n\
         nenhuma dos dois lados: {}\n\
         skill diferente da usada: {}\n\
         só o roteador indicou: {}\n\
         só o Claude usou: {}\n\
         modelo decidido entre os usados: {} de {}",
        p.total,
        p.igual,
        p.nenhuma,
        p.diferente,
        p.so_roteador,
        p.so_claude,
        p.modelo_igual,
        p.modelo_comparado
    );
    0
}

#[cfg(test)]
mod testes {
    use super::*;
    use serde_json::json;

    #[test]
    fn explica_a_etapa_e_a_nota() {
        let e = |d: Value| explicar(&d, "x", 0.65);
        assert_eq!(
            e(json!({"skill": "x", "skill_motivo": "jev"})),
            "indicada (motivo: jev)"
        );
        assert!(e(json!({"falha": "timeout"})).contains("timeout"));
        assert!(
            e(json!({"skill": "y", "skill_motivo": "manual"})).contains("`y` entrou por manual")
        );
        assert!(e(json!({"atalho": "continuidade"})).contains("atalho: continuidade"));
        let d = json!({"skill_candidata": "x", "skill_chance": 0.8, "skill_encaixe": 0.4});
        assert!(e(d).contains("encaixe 0.40, mínimo 0.65"));
        let d = json!({"skill_candidata": "x", "skill_chance": 0.3, "skill_confianca": 0.2});
        assert!(e(d).contains("chance 0.30, confiança 0.20"));
        let d = json!({"skill_candidata": "y", "skill_chance": 0.9, "skill_segunda": "x",
                       "skill_segunda_chance": 0.05});
        assert!(e(d).contains("em segundo, com 0.05; venceu `y` (0.90)"));
        assert!(e(json!({"skill_candidata": "y", "skill_chance": 0.9})).contains("fora das duas"));
    }
}
