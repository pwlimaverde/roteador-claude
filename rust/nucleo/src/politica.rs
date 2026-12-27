//! Política explícita: respostas do classificador → nível, modelo, especialista, skill.
//!
//! Função pura; o contrato é o corpus (`corpus/casos.json`, casos `politica`).

use crate::json::{campo, numero, ou_zero, verdadeiro, NULO};
use serde_json::{json, Map, Value};

/// Níveis em ordem crescente.
pub const ORDEM: [&str; 3] = ["simples", "rotina", "dificil"];
/// Confiança mínima em OUTRO especialista para trocar o herdado numa continuação.
pub const TROCA_ESPECIALISTA_CONTINUACAO: f64 = 0.8;
/// Encaixe mínimo (probabilidade de a skill fazer o que foi pedido) para indicá-la.
/// Medido em `corpus/avaliar_casos.json`: as escolhas certas ficam em 0,77 ou mais.
pub const ENCAIXE_SKILL_MIN: f64 = 0.65;
/// Chance na primeira etapa que dispensa o mínimo acima (mensagem curta, como "pode commitar")...
pub const CHANCE_SKILL_FORTE: f64 = 0.75;
/// ...desde que a releitura não reprove a skill.
const ENCAIXE_REPROVADO: f64 = 0.3;
/// Gatilho de até 3 letras só casa como palavra inteira.
pub const TAMANHO_GATILHO_CURTO: usize = 3;

/// Entrada de uma decisão (o que o gancho junta antes de decidir).
#[derive(Debug, Default, Clone)]
pub struct Entrada<'a> {
    pub texto: &'a str,
    pub anterior: Option<&'a Value>,
    pub nivel_forcado: Option<&'a str>,
    pub skill_forcada: Option<&'a str>,
    pub fase_skill: Option<&'a str>,
}

fn indice(nivel: &str) -> Option<usize> {
    ORDEM.iter().position(|n| *n == nivel)
}

fn limiar(lim: &Value, chave: &str, padrao: f64) -> f64 {
    numero(campo(lim, chave)).unwrap_or(padrao)
}

/// `politica.versao` da configuração (1 = comportamento anterior ao plano 49).
pub fn versao_politica(config: &Value) -> i64 {
    match campo(campo(config, "politica"), "versao") {
        Value::Null => 1,
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|x| x.trunc() as i64))
            .unwrap_or(1),
        Value::Bool(b) => i64::from(*b),
        Value::String(s) => s.trim().parse().unwrap_or(1),
        _ => 1,
    }
}

/// Sobe no máximo um nível.
pub fn subir(nivel: &str) -> &'static str {
    let i = indice(nivel).unwrap_or(1);
    ORDEM[(i + 1).min(ORDEM.len() - 1)]
}

fn caractere_de_palavra(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Gatilho no texto: início de palavra; os curtos (até 3 letras) só como palavra inteira.
/// O `regex` do Rust não tem lookaround: as bordas são conferidas à mão.
pub fn tem_gatilho(texto: &str, gatilhos: &[String]) -> bool {
    let baixo = texto.to_lowercase();
    for gatilho in gatilhos {
        let g = gatilho.trim().to_lowercase();
        if g.is_empty() {
            continue;
        }
        let curto = g.chars().count() <= TAMANHO_GATILHO_CURTO;
        // Todo início possível, inclusive ocorrências sobrepostas (a busca
        // testa cada posição; `match_indices` pularia as sobrepostas).
        let mut busca = 0;
        while let Some(rel) = baixo[busca..].find(&g) {
            let inicio = busca + rel;
            let antes_ok = baixo[..inicio]
                .chars()
                .next_back()
                .is_none_or(|c| !caractere_de_palavra(c));
            let depois_ok = !curto
                || baixo[inicio + g.len()..]
                    .chars()
                    .next()
                    .is_none_or(|c| !caractere_de_palavra(c));
            if antes_ok && depois_ok {
                return true;
            }
            // Avança um caractere (não um byte) a partir do início rejeitado.
            busca = inicio + baixo[inicio..].chars().next().map_or(1, char::len_utf8);
        }
    }
    false
}

/// Probabilidades em ordem decrescente, estável (empate mantém a ordem do JSON).
fn ordenar(probs: &Map<String, Value>, sem_nenhuma: bool) -> Vec<(String, Value)> {
    let mut lista: Vec<(String, Value)> = probs
        .iter()
        .filter(|(k, _)| !(sem_nenhuma && k.as_str() == "nenhuma"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    lista.sort_by(|a, b| {
        let (x, y) = (numero(&a.1).unwrap_or(0.0), numero(&b.1).unwrap_or(0.0));
        y.partial_cmp(&x).unwrap_or(std::cmp::Ordering::Equal)
    });
    lista
}

/// Desempate entre skills parecidas: (skill, aplicou_regra).
pub fn resolver_par(
    config: &Value,
    probs: &Map<String, Value>,
    texto: &str,
) -> (Option<String>, bool) {
    let ordenadas = ordenar(probs, true);
    if ordenadas.len() < 2 {
        return (None, false);
    }
    let (a, pa) = (&ordenadas[0].0, numero(&ordenadas[0].1).unwrap_or(0.0));
    let (b, pb) = (&ordenadas[1].0, numero(&ordenadas[1].1).unwrap_or(0.0));
    let lim = limiar(campo(config, "limiares"), "soma_par_concorrente_min", 0.0);
    let regras = campo(config, "pares_concorrentes")
        .as_array()
        .cloned()
        .unwrap_or_default();
    for regra in &regras {
        let mut par: Vec<String> = campo(regra, "par")
            .as_array()
            .map(|v| {
                v.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        par.sort();
        par.dedup();
        let mut ab = vec![a.clone(), b.clone()];
        ab.sort();
        ab.dedup();
        if ab == par && pa + pb > lim {
            let gatilhos: Vec<String> = campo(regra, "gatilhos")
                .as_array()
                .map(|v| {
                    v.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if tem_gatilho(texto, &gatilhos) {
                return (
                    campo(regra, "especializada").as_str().map(str::to_string),
                    true,
                );
            }
            return (Some(a.clone()), true);
        }
    }
    (None, false)
}

fn modelo_do_nivel(config: &Value, nivel: &str) -> Value {
    campo(campo(campo(config, "niveis"), nivel), "modelo").clone()
}

/// Nível cujo modelo é `modelo` (ex.: "sonnet" → "rotina").
pub fn nivel_do_modelo(config: &Value, modelo: Option<&str>) -> Option<&'static str> {
    let modelo = modelo?;
    ORDEM
        .iter()
        .copied()
        .find(|n| modelo_do_nivel(config, n).as_str() == Some(modelo))
}

/// Famílias de modelo, da menor para a maior.
pub const FAMILIAS: [&str; 3] = ["haiku", "sonnet", "opus"];

/// O modelo em uso (`claude-opus-5-6`) é o pedido (`haiku`) ou um superior? A ordem é a das famílias,
/// não a de `niveis`: a sessão pode estar em um modelo que nenhum nível usa. Fora das famílias, só
/// vale o próprio modelo pedido.
pub fn modelo_atende(em_uso: &str, pedido: &str) -> bool {
    let ordem = |m: &str| FAMILIAS.iter().position(|f| m.contains(f));
    !pedido.is_empty()
        && (em_uso.contains(pedido)
            || matches!((ordem(em_uso), ordem(pedido)), (Some(u), Some(p)) if u >= p))
}

/// Sobe `modelo` até o piso de `modelo_minimo` para o especialista da decisão. Só o modelo muda: o
/// nível segue sendo o da tarefa. Nunca desce, e piso fora de `niveis` é ignorado.
pub fn aplicar_modelo_minimo(config: &Value, d: &mut Map<String, Value>) {
    let Some(minimo) = d
        .get("especialista")
        .and_then(Value::as_str)
        .and_then(|e| campo(config, "modelo_minimo").get(e))
        .and_then(Value::as_str)
    else {
        return;
    };
    let nivel = d.get("nivel_final").and_then(Value::as_str);
    let (Some(piso), Some(atual)) = (
        nivel_do_modelo(config, Some(minimo)).and_then(indice),
        nivel.and_then(indice),
    ) else {
        return;
    };
    if atual < piso {
        d.insert("modelo".into(), json!(minimo));
        d.insert("modelo_motivo".into(), json!("minimo"));
    }
}

fn texto_opcional(v: &Value) -> Option<&str> {
    v.as_str()
}

/// A decisão.
pub fn decidir(config: &Value, respostas: &Value, e: &Entrada<'_>) -> Map<String, Value> {
    let lim = campo(config, "limiares");
    let mut d = Map::new();
    let anterior = e.anterior.filter(|a| !a.is_null());

    // Continuação herda a tarefa anterior.
    let cont = campo(campo(respostas, "continuacao"), "noul").clone();
    let herda = anterior.is_some()
        && numero(&cont).is_some_and(|c| c > limiar(lim, "continuacao_herda", f64::INFINITY));
    d.insert("continuacao".into(), cont);
    d.insert("retomar".into(), Value::Bool(herda));

    // Nível.
    let r_nivel = campo(respostas, "nivel");
    let escolha_nivel = campo(r_nivel, "choice");
    let conf_nivel = campo(r_nivel, "confidence");
    d.insert("nivel_jev".into(), escolha_nivel.clone());
    d.insert("nivel_confianca".into(), conf_nivel.clone());
    let risco_valor = campo(campo(respostas, "risco"), "noul").clone();
    d.insert("risco".into(), risco_valor.clone());
    let mut escalada: Value = Value::Null;
    let mut nivel: String;
    if let Some(forcado) = e.nivel_forcado.filter(|n| !n.is_empty()) {
        nivel = forcado.to_string();
        escalada = json!("manual");
    } else {
        nivel = escolha_nivel
            .as_str()
            .filter(|n| indice(n).is_some())
            .unwrap_or("rotina")
            .to_string();
        let risco = ou_zero(&risco_valor);
        let v2 = versao_politica(config) >= 2;
        let conf = numero(conf_nivel);
        let mut motivo_sobe: Option<&str> = None;
        if risco > limiar(lim, "risco_sobe_nivel", f64::INFINITY) {
            motivo_sobe = Some("risco");
        } else if conf.is_some_and(|c| c < limiar(lim, "confianca_nivel_min", f64::NEG_INFINITY))
            // v2: a confiança baixa só leva `simples` a `rotina` (defeito 4).
            && (!v2 || nivel == "simples")
        {
            motivo_sobe = Some("confianca");
        }
        if let Some(motivo) = motivo_sobe {
            if subir(&nivel) != nivel {
                nivel = subir(&nivel).to_string();
                escalada = json!(motivo);
            }
        }
        // v2: confirmação curta e segura desce mesmo na continuação.
        let desce = v2
            && escolha_nivel.as_str() == Some("simples")
            && conf.is_some_and(|c| c >= limiar(lim, "desce_continuacao_confianca", 0.8))
            && risco < limiar(lim, "desce_continuacao_risco", 0.3);
        if let (true, Some(ant)) = (herda, anterior) {
            if let Some(nivel_ant) = campo(ant, "nivel_final")
                .as_str()
                .filter(|n| indice(n).is_some())
            {
                if !desce && indice(nivel_ant) > indice(&nivel) {
                    nivel = nivel_ant.to_string();
                    escalada = json!("continuacao");
                }
            }
        }
    }
    // Ordem de chaves fixa: o log JSONL fica comparável entre versões.
    d.insert("nivel_final".into(), json!(nivel));
    d.insert("escalada".into(), escalada);
    d.insert("modelo".into(), modelo_do_nivel(config, &nivel));

    // Skill.
    let r_skill = campo(respostas, "skill");
    let probs = if verdadeiro(campo(r_skill, "probabilities")) {
        campo(r_skill, "probabilities")
            .as_object()
            .cloned()
            .unwrap_or_default()
    } else {
        Map::new()
    };
    let ordenadas = ordenar(&probs, false);
    let escolha_skill = campo(r_skill, "choice");
    d.insert("skill_candidata".into(), escolha_skill.clone());
    let chance_valor = if verdadeiro(r_skill) {
        escolha_skill
            .as_str()
            .and_then(|c| probs.get(c))
            .cloned()
            .unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    d.insert("skill_chance".into(), chance_valor.clone());
    d.insert(
        "skill_confianca".into(),
        campo(r_skill, "confidence").clone(),
    );
    if ordenadas.len() > 1 {
        d.insert("skill_segunda".into(), json!(ordenadas[1].0));
        d.insert("skill_segunda_chance".into(), ordenadas[1].1.clone());
    }
    let (mut skill, mut motivo): (Value, Value) = (Value::Null, Value::Null);
    if let Some(s) = e.skill_forcada.filter(|s| !s.is_empty()) {
        (skill, motivo) = (json!(s), json!("manual"));
    } else if let Some(s) = e.fase_skill.filter(|s| !s.is_empty()) {
        (skill, motivo) = (json!(s), json!("fase"));
    } else {
        // Skill nova aceita pelo classificador vence a herdada; sem ela, herda.
        let chance = ou_zero(&chance_valor);
        let conf = ou_zero(campo(r_skill, "confidence"));
        // Com a releitura das finalistas, quem decide é o encaixe da escolhida: as chances só
        // comparam opções entre si, e duas skills parecidas as dividem.
        let encaixe = numero(campo(r_skill, "encaixe"));
        let aceita = verdadeiro(escolha_skill)
            && escolha_skill.as_str() != Some("nenhuma")
            && match encaixe {
                Some(e) => {
                    let nenhuma = ou_zero(campo(r_skill, "chance_nenhuma"));
                    let forte = ou_zero(campo(r_skill, "chance_inicial"))
                        >= limiar(lim, "chance_skill_forte", CHANCE_SKILL_FORTE);
                    nenhuma < 0.5
                        && (e >= limiar(lim, "encaixe_skill_min", ENCAIXE_SKILL_MIN)
                            || (forte && e >= ENCAIXE_REPROVADO))
                }
                None => {
                    chance > limiar(lim, "chance_skill_min", f64::INFINITY)
                        && conf >= limiar(lim, "confianca_skill_min", f64::INFINITY)
                }
            };
        if let Some(e) = encaixe {
            d.insert("skill_encaixe".into(), json!(e));
        }
        if aceita {
            (skill, motivo) = (escolha_skill.clone(), json!("jev"));
        } else {
            // Finalista reprovada na releitura não volta pelo desempate.
            let (par, aplicou) = if encaixe.is_some() {
                (None, false)
            } else {
                resolver_par(config, &probs, e.texto)
            };
            if aplicou {
                (skill, motivo) = (par.map(Value::String).unwrap_or(Value::Null), json!("par"));
            } else if let Some(ant) = anterior.filter(|_| herda) {
                if verdadeiro(campo(ant, "skill")) {
                    (skill, motivo) = (campo(ant, "skill").clone(), json!("continuacao"));
                }
            }
        }
    }
    d.insert("skill".into(), skill.clone());
    d.insert("skill_motivo".into(), motivo);

    // Especialista.
    let r_esp = campo(respostas, "especialista");
    let escolha_esp = campo(r_esp, "choice");
    d.insert("especialista_jev".into(), escolha_esp.clone());
    d.insert(
        "especialista_confianca".into(),
        campo(r_esp, "confidence").clone(),
    );
    let conf_esp = ou_zero(campo(r_esp, "confidence"));
    let troca_min = limiar(
        lim,
        "troca_especialista_continuacao",
        TROCA_ESPECIALISTA_CONTINUACAO,
    );
    let esp_anterior = anterior.map(|a| campo(a, "especialista")).unwrap_or(&NULO);
    let (mut esp, mut motivo_esp): (Value, &str);
    let pede_troca =
        verdadeiro(escolha_esp) && escolha_esp != esp_anterior && conf_esp >= troca_min;
    if herda && verdadeiro(esp_anterior) && !pede_troca {
        (esp, motivo_esp) = (esp_anterior.clone(), "continuacao");
    } else if verdadeiro(escolha_esp)
        && conf_esp >= limiar(lim, "confianca_especialista_min", f64::INFINITY)
    {
        (esp, motivo_esp) = (escolha_esp.clone(), "jev");
    } else {
        (esp, motivo_esp) = (json!("general-purpose"), "fallback");
    }
    // A skill escolhida leva o especialista dela quando não há um específico.
    if esp.as_str() == Some("general-purpose") && verdadeiro(&skill) {
        if let Some(mapeado) = skill
            .as_str()
            .and_then(|s| campo(config, "skill_para_especialista").get(s))
        {
            (esp, motivo_esp) = (mapeado.clone(), "skill");
        }
    }
    d.insert("especialista".into(), esp);
    d.insert("especialista_motivo".into(), json!(motivo_esp));
    // O nível pedido na mensagem vence o piso.
    if e.nivel_forcado.is_none_or(str::is_empty) {
        aplicar_modelo_minimo(config, &mut d);
    }
    d
}

/// Decisão quando o classificador falhou: valem o que o usuário forçou e, no resto, a decisão que
/// a tarefa já tinha. Só sem as duas entra `nivel_em_falha`.
pub fn decisao_de_falha(config: &Value, motivo: &Value, e: &Entrada<'_>) -> Map<String, Value> {
    let forcado = e.nivel_forcado.filter(|n| indice(n).is_some());
    let da_anterior = |chave: &str| {
        e.anterior
            .and_then(|a| texto_opcional(campo(a, chave)))
            .filter(|t| !t.is_empty())
    };
    let nivel = forcado
        .or(da_anterior("nivel_final").filter(|n| indice(n).is_some()))
        .or(texto_opcional(campo(config, "nivel_em_falha")))
        .unwrap_or("rotina");
    let cheio = |s: Option<&'_ str>| s.filter(|s| !s.is_empty()).map(str::to_string);
    let (skill, skill_motivo) = if let Some(s) = cheio(e.skill_forcada) {
        (Some(s), "manual")
    } else if let Some(s) = cheio(e.fase_skill) {
        (Some(s), "fase")
    } else if let Some(s) = cheio(da_anterior("skill")) {
        (Some(s), "continuacao")
    } else {
        (None, "falha")
    };
    let mut d = Map::new();
    d.insert("falha".into(), motivo.clone());
    d.insert("nivel_final".into(), json!(nivel));
    if forcado.is_some() {
        d.insert("escalada".into(), json!("manual"));
    }
    d.insert("modelo".into(), modelo_do_nivel(config, nivel));
    d.insert(
        "especialista".into(),
        json!(da_anterior("especialista").unwrap_or("general-purpose")),
    );
    d.insert("skill".into(), json!(skill));
    d.insert("skill_motivo".into(), json!(skill_motivo));
    d.insert("retomar".into(), Value::Bool(false));
    if forcado.is_none() {
        aplicar_modelo_minimo(config, &mut d);
    }
    d
}

#[cfg(test)]
mod testes {
    use super::*;

    fn config() -> Value {
        json!({
            "politica": {"versao": 2},
            "limiares": {"risco_sobe_nivel": 0.7, "confianca_nivel_min": 0.6, "continuacao_herda": 0.55,
                         "confianca_especialista_min": 0.5, "chance_skill_min": 0.5, "confianca_skill_min": 0.65,
                         "soma_par_concorrente_min": 0.6},
            "niveis": {"simples": {"modelo": "haiku"}, "rotina": {"modelo": "sonnet"}, "dificil": {"modelo": "opus"}},
            "pares_concorrentes": [{"par": ["code-review", "pr-review"], "especializada": "pr-review",
                                    "gatilhos": ["pr", "pull request"]}],
            "skill_para_especialista": {"code-review": "Code Reviewer"}
        })
    }

    #[test]
    fn gatilho_com_ocorrencias_sobrepostas() {
        // `zx-x-x`: a 1ª ocorrência de `x-x` é rejeitada (antes vem `z`); a sobreposta casa.
        assert!(tem_gatilho("zx-x-x", &["x-x".to_string()]));
        assert!(!tem_gatilho("zx-x", &["x-x".to_string()]));
    }

    #[test]
    fn gatilho_curto_e_palavra_inteira() {
        let g = vec!["pr".to_string()];
        assert!(tem_gatilho("revisa o pr 42", &g));
        assert!(!tem_gatilho("revisa o problema de prod", &g));
        assert!(tem_gatilho("refatorar", &["refator".to_string()]));
        assert!(!tem_gatilho("xrefator", &["refator".to_string()]));
    }

    #[test]
    fn risco_sobe_um_nivel() {
        let r = json!({"nivel": {"choice": "rotina", "confidence": 0.9}, "risco": {"noul": 0.9}});
        let d = decidir(
            &config(),
            &r,
            &Entrada {
                texto: "x",
                ..Default::default()
            },
        );
        assert_eq!(d["nivel_final"], "dificil");
        assert_eq!(d["escalada"], "risco");
        assert_eq!(d["modelo"], "opus");
    }

    #[test]
    fn confianca_baixa_so_leva_simples_a_rotina_na_v2() {
        let r = json!({"nivel": {"choice": "rotina", "confidence": 0.4}});
        let d = decidir(&config(), &r, &Entrada::default());
        assert_eq!(d["nivel_final"], "rotina");
        let r = json!({"nivel": {"choice": "simples", "confidence": 0.4}});
        assert_eq!(
            decidir(&config(), &r, &Entrada::default())["escalada"],
            "confianca"
        );
    }

    #[test]
    fn continuacao_herda_e_confirmacao_desce() {
        let ant = json!({"nivel_final": "dificil", "especialista": "Bug Fixer", "skill": "bug-investigation"});
        let r =
            json!({"nivel": {"choice": "rotina", "confidence": 0.9}, "continuacao": {"noul": 0.8}});
        let e = Entrada {
            anterior: Some(&ant),
            ..Default::default()
        };
        let d = decidir(&config(), &r, &e);
        assert_eq!(
            (d["nivel_final"].as_str(), d["especialista"].as_str()),
            (Some("dificil"), Some("Bug Fixer"))
        );
        let r = json!({"nivel": {"choice": "simples", "confidence": 0.9}, "risco": {"noul": 0.1},
                       "continuacao": {"noul": 0.9}});
        assert_eq!(decidir(&config(), &r, &e)["nivel_final"], "simples");
    }

    #[test]
    fn par_e_especialista_pela_skill() {
        let r = json!({"skill": {"choice": "code-review", "confidence": 0.5,
                                 "probabilities": {"code-review": 0.4, "pr-review": 0.3, "nenhuma": 0.3}}});
        let d = decidir(
            &config(),
            &r,
            &Entrada {
                texto: "revisa o pr",
                ..Default::default()
            },
        );
        assert_eq!(d["skill"], "pr-review");
        assert_eq!(d["skill_motivo"], "par");
        let r = json!({"skill": {"choice": "code-review", "confidence": 0.9, "probabilities": {"code-review": 0.9}}});
        let d = decidir(&config(), &r, &Entrada::default());
        assert_eq!(
            (
                d["especialista"].as_str(),
                d["especialista_motivo"].as_str()
            ),
            (Some("Code Reviewer"), Some("skill"))
        );
    }

    fn config_com_piso() -> Value {
        let mut c = config();
        c["modelo_minimo"] = json!({"Code Reviewer": "opus", "Bug Fixer": "sonnet", "Outro": "x"});
        c
    }

    fn decide(esp: &str, nivel: &str, forcado: Option<&str>) -> Map<String, Value> {
        let r = json!({"nivel": {"choice": nivel, "confidence": 0.9},
                       "especialista": {"choice": esp, "confidence": 0.9}});
        let e = Entrada {
            nivel_forcado: forcado,
            ..Default::default()
        };
        decidir(&config_com_piso(), &r, &e)
    }

    #[test]
    fn modelo_em_uso_igual_ou_superior_ao_pedido() {
        for (em_uso, pedido, atende) in [
            ("claude-haiku-5-5", "haiku", true),
            ("claude-sonnet-5-6", "haiku", true),
            ("claude-opus-5-6", "haiku", true),
            ("claude-opus-5-6", "claude-sonnet-5-6", true),
            ("claude-opus-5-1", "claude-opus-5-6", true),
            ("claude-haiku-5-5", "sonnet", false),
            ("claude-sonnet-5-6", "opus", false),
            // Fora das famílias: só o próprio modelo.
            ("outro-modelo", "outro-modelo", true),
            ("outro-modelo", "haiku", false),
            ("claude-opus-5-6", "outro-modelo", false),
            ("claude-opus-5-6", "", false),
            ("", "haiku", false),
        ] {
            assert_eq!(modelo_atende(em_uso, pedido), atende, "{em_uso} x {pedido}");
        }
    }

    #[test]
    fn modelo_minimo_sobe_o_modelo_sem_mudar_o_nivel() {
        let d = decide("Code Reviewer", "simples", None);
        assert_eq!(
            (&d["modelo"], &d["nivel_final"], &d["modelo_motivo"]),
            (&json!("opus"), &json!("simples"), &json!("minimo"))
        );
        // O especialista que veio da skill também tem piso.
        let r = json!({"nivel": {"choice": "rotina", "confidence": 0.9},
                       "skill": {"choice": "code-review", "confidence": 0.9,
                                 "probabilities": {"code-review": 0.9}}});
        let d = decidir(&config_com_piso(), &r, &Entrada::default());
        assert_eq!(d["modelo"], "opus");
    }

    #[test]
    fn modelo_minimo_nao_desce_nem_atinge_os_outros() {
        for (esp, nivel, modelo) in [
            ("Bug Fixer", "dificil", "opus"),
            ("Bug Fixer", "rotina", "sonnet"),
            ("Sem Piso", "simples", "haiku"),
            // Piso que não é modelo de nenhum nível.
            ("Outro", "simples", "haiku"),
        ] {
            let d = decide(esp, nivel, None);
            assert_eq!(d["modelo"], modelo, "{esp} {nivel}");
            assert!(!d.contains_key("modelo_motivo"), "{esp} {nivel}");
        }
    }

    #[test]
    fn nivel_pedido_vence_o_modelo_minimo() {
        let d = decide("Code Reviewer", "dificil", Some("simples"));
        assert_eq!(d["modelo"], "haiku");
    }

    #[test]
    fn modelo_minimo_vale_com_o_classificador_fora() {
        let ant = json!({"nivel_final": "simples", "especialista": "Code Reviewer"});
        let mut e = Entrada {
            anterior: Some(&ant),
            ..Default::default()
        };
        let d = decisao_de_falha(&config_com_piso(), &json!("timeout"), &e);
        assert_eq!(d["modelo"], "opus");
        e.nivel_forcado = Some("simples");
        let d = decisao_de_falha(&config_com_piso(), &json!("timeout"), &e);
        assert_eq!(d["modelo"], "haiku");
    }

    #[test]
    fn falha() {
        let e = Entrada {
            fase_skill: Some("prevc-planning"),
            ..Default::default()
        };
        let d = decisao_de_falha(&config(), &json!("timeout"), &e);
        assert_eq!(d["skill_motivo"], "fase");
        assert_eq!(d["modelo"], "sonnet");
        assert_eq!(nivel_do_modelo(&config(), Some("opus")), Some("dificil"));
        let ant = json!({"nivel_final": "dificil", "especialista": "Bug Fixer", "skill": "x"});
        let mut e = Entrada {
            anterior: Some(&ant),
            ..Default::default()
        };
        let d = decisao_de_falha(&config(), &json!("timeout"), &e);
        assert_eq!(
            (&d["modelo"], &d["especialista"], &d["skill"]),
            (&json!("opus"), &json!("Bug Fixer"), &json!("x"))
        );
        // O nível pedido vence o da tarefa, também para baixo.
        e.nivel_forcado = Some("simples");
        assert_eq!(
            decisao_de_falha(&config(), &json!("timeout"), &e)["modelo"],
            "haiku"
        );
    }
}

#[cfg(test)]
mod testes_encaixe {
    use super::*;

    fn skill(encaixe: f64, inicial: f64, nenhuma: f64) -> Value {
        let config = json!({"limiares": {"chance_skill_min": 0.5, "confianca_skill_min": 0.65,
                                         "soma_par_concorrente_min": 0.6},
                            "pares_concorrentes": [{"par": ["a", "b"], "especializada": "b",
                                                    "gatilhos": ["x"]}]});
        let r = json!({"skill": {"choice": "a", "encaixe": encaixe, "chance_inicial": inicial,
                                 "chance_nenhuma": nenhuma,
                                 "probabilities": {"a": 0.6, "b": 0.4}}});
        let e = Entrada {
            texto: "x",
            ..Entrada::default()
        };
        decidir(&config, &r, &e)["skill"].clone()
    }

    #[test]
    fn encaixe_decide_a_skill() {
        assert_eq!(skill(0.9, 0.3, 0.1), "a");
        assert_eq!(skill(0.9, 0.3, 0.6), Value::Null);
        assert_eq!(skill(0.5, 0.7, 0.1), Value::Null);
        assert_eq!(skill(0.4, 0.85, 0.1), "a");
        assert_eq!(skill(0.2, 0.95, 0.0), Value::Null);
    }
}
