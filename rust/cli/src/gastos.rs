//! Leitura das transcrições locais do Claude Code: gasto por dia, modelo, agente e tarefa
//! (`roteador gastos`) e skills de fato usadas (`catalogo enxugar`, `avaliar --sombra`).
//!
//! Cada resposta conta uma vez: a transcrição repete a mensagem a cada bloco, e uma sessão
//! bifurcada copia as da original. Nada sai da máquina, e o texto das conversas não é impresso.

use crate::caminhos::Caminhos;
use crate::relogio::{agora, dia_local};
use crate::tarefas;
use roteador_nucleo::json::{campo, ou_zero};
use roteador_nucleo::tempo::ler_iso;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

const DIA_S: i64 = 86_400;

/// Dólares por milhão de tokens: entrada, cache de 5 min, cache de 1 h, leitura do cache e saída.
/// Tabela da API em 2026-12-26 (platform.claude.com, "Pricing"); `gastos.precos` da configuração
/// acrescenta ou troca linhas.
const PRECOS: &[(&str, [f64; 5])] = &[
    ("claude-fable-5-2", [8.0, 10.0, 16.0, 0.20, 40.0]),
    ("claude-fable-5-1", [10.0, 12.5, 20.0, 0.25, 50.0]),
    ("claude-fable-5", [10.0, 12.5, 20.0, 1.0, 50.0]),
    ("claude-opus-5-6", [4.0, 5.0, 8.0, 0.20, 20.0]),
    ("claude-opus-5-5", [4.0, 5.0, 8.0, 0.20, 20.0]),
    ("claude-opus-5", [5.0, 6.25, 10.0, 0.50, 25.0]),
    ("claude-opus-4-8", [5.0, 6.25, 10.0, 0.50, 25.0]),
    ("claude-opus-4-7", [5.0, 6.25, 10.0, 0.50, 25.0]),
    ("claude-opus-4-6", [5.0, 6.25, 10.0, 0.50, 25.0]),
    ("claude-opus-4-5", [5.0, 6.25, 10.0, 0.50, 25.0]),
    ("claude-sonnet-5-6", [2.0, 2.5, 4.0, 0.10, 10.0]),
    ("claude-sonnet-5-5", [2.0, 2.5, 4.0, 0.10, 10.0]),
    ("claude-sonnet-5", [2.0, 2.5, 4.0, 0.20, 10.0]),
    ("claude-sonnet-4-6", [3.0, 3.75, 6.0, 0.30, 15.0]),
    ("claude-sonnet-4-5", [3.0, 3.75, 6.0, 0.30, 15.0]),
    ("claude-haiku-5-5", [0.10, 0.125, 0.20, 0.01, 0.50]),
    ("claude-haiku-4-5", [1.0, 1.25, 2.0, 0.10, 5.0]),
];
/// O Haiku 5.5 custa cinco vezes mais quando o pedido passa de 100 mil tokens.
const HAIKU_LONGO: (&str, f64, f64) = ("claude-haiku-5-5", 100_000.0, 5.0);

#[derive(Debug, Clone, Default)]
pub struct Resposta {
    pub em: i64,
    pub sessao: String,
    /// Vazio na sessão principal.
    pub agente: String,
    pub tipo_agente: String,
    pub modelo: String,
    /// Entrada, cache de 5 min, cache de 1 h, leitura do cache e saída.
    pub tokens: [f64; 5],
    pub skills: Vec<String>,
}

/// Nome sem o sufixo de data (`-20251001`) e sem a marca de contexto (`[1m]`).
fn modelo_base(modelo: &str) -> &str {
    let m = modelo.split('[').next().unwrap_or(modelo);
    match m.rsplit_once('-') {
        Some((base, data)) if data.len() == 8 && data.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => m,
    }
}

/// `None` quando o modelo não está na tabela: o gasto aparece só em tokens.
fn custo(r: &Resposta, precos: &Value) -> Option<f64> {
    let modelo = modelo_base(&r.modelo);
    let da_config = campo(precos, modelo)
        .as_array()
        .filter(|l| l.len() == 5)
        .map(|l| {
            let mut p = [0.0; 5];
            for (a, b) in p.iter_mut().zip(l) {
                *a = ou_zero(b);
            }
            p
        });
    let tabela = || PRECOS.iter().find(|(m, _)| *m == modelo).map(|(_, p)| *p);
    let fator = if da_config.is_none()
        && modelo == HAIKU_LONGO.0
        && r.tokens[..4].iter().sum::<f64>() > HAIKU_LONGO.1
    {
        HAIKU_LONGO.2
    } else {
        1.0
    };
    let p = da_config.or_else(tabela)?;
    Some(r.tokens.iter().zip(p).map(|(t, v)| t * v).sum::<f64>() * fator / 1e6)
}

fn transcricoes(pasta: &Path, nivel: usize, saida: &mut Vec<PathBuf>) {
    let Ok(lidas) = fs::read_dir(pasta) else {
        return;
    };
    for e in lidas.flatten() {
        let p = e.path();
        // Sem seguir links: um laço não prende a leitura.
        match e.file_type() {
            Ok(t) if t.is_dir() && nivel > 0 => transcricoes(&p, nivel - 1, saida),
            Ok(t) if t.is_file() && p.extension().is_some_and(|x| x == "jsonl") => saida.push(p),
            _ => {}
        }
    }
}

fn pasta_da_transcricao(projeto: &Path) -> String {
    projeto
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Respostas desde `desde`, sem repetição. `projeto`: só as sessões abertas nele ou abaixo dele.
pub fn respostas(c: &Caminhos, projeto: Option<&Path>, desde: i64) -> Vec<Resposta> {
    let nome = projeto.map(pasta_da_transcricao);
    let mut arquivos = Vec::new();
    for e in fs::read_dir(c.claude_usuario.join("projects"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let pasta = e.file_name().to_string_lossy().into_owned();
        if nome.as_ref().is_none_or(|n| pasta.starts_with(n.as_str())) {
            let mut achados = Vec::new();
            transcricoes(&e.path(), 4, &mut achados);
            let exata = nome.as_ref().is_none_or(|n| *n == pasta);
            arquivos.extend(achados.into_iter().map(|a| (a, exata)));
        }
    }
    // Ordem fixa: numa sessão bifurcada, a mensagem repetida fica sempre com o mesmo dono.
    arquivos.sort();
    let mut vistas: HashMap<String, Resposta> = HashMap::new();
    for (arquivo, exata) in arquivos {
        let recente = fs::metadata(&arquivo)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .is_some_and(|t| i64::try_from(t.as_secs()).unwrap_or(i64::MAX) >= desde);
        if recente {
            let dentro = projeto.filter(|_| !exata);
            ler_transcricao(&arquivo, dentro, desde, &mut vistas);
        }
    }
    let mut saida: Vec<Resposta> = vistas.into_values().collect();
    saida.sort_by(|a, b| (a.em, &a.sessao).cmp(&(b.em, &b.sessao)));
    saida
}

fn ler_transcricao(
    arquivo: &Path,
    dentro: Option<&Path>,
    desde: i64,
    vistas: &mut HashMap<String, Resposta>,
) {
    let Ok(f) = fs::File::open(arquivo) else {
        return;
    };
    let agente = arquivo
        .file_stem()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix("agent-"))
        .unwrap_or("")
        .to_string();
    let tipo = if agente.is_empty() {
        String::new()
    } else {
        crate::armazem::ler_json(&arquivo.with_extension("meta.json"))
            .and_then(|m| campo(&m, "agentType").as_str().map(str::to_string))
            .unwrap_or_else(|| "?".into())
    };
    let mut leitor = BufReader::new(f);
    let mut bruto = Vec::new();
    loop {
        bruto.clear();
        match leitor.read_until(b'\n', &mut bruto) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let linha = String::from_utf8_lossy(&bruto);
        if !linha.contains("\"assistant\"") || !linha.contains("\"usage\"") {
            continue;
        }
        let Ok(d) = serde_json::from_str::<Value>(&linha) else {
            continue;
        };
        let m = campo(&d, "message");
        let modelo = campo(m, "model").as_str().unwrap_or("");
        let (Some(id), Some(em)) = (
            campo(m, "id").as_str(),
            campo(&d, "timestamp").as_str().and_then(ler_iso),
        ) else {
            continue;
        };
        let fora = dentro.is_some_and(|p| {
            !campo(&d, "cwd")
                .as_str()
                .is_some_and(|w| Path::new(w).starts_with(p))
        });
        if campo(&d, "type") != "assistant" || modelo == "<synthetic>" || em < desde || fora {
            continue;
        }
        let u = campo(m, "usage");
        let criado = ou_zero(campo(u, "cache_creation_input_tokens"));
        let uma_hora = ou_zero(campo(
            campo(u, "cache_creation"),
            "ephemeral_1h_input_tokens",
        ));
        let tokens = [
            ou_zero(campo(u, "input_tokens")),
            (criado - uma_hora).max(0.0),
            uma_hora,
            ou_zero(campo(u, "cache_read_input_tokens")),
            ou_zero(campo(u, "output_tokens")),
        ];
        let r = vistas.entry(id.to_string()).or_insert_with(|| Resposta {
            em,
            sessao: campo(&d, "sessionId").as_str().unwrap_or("").to_string(),
            agente: agente.clone(),
            tipo_agente: tipo.clone(),
            modelo: modelo.to_string(),
            ..Resposta::default()
        });
        // A linha seguinte da mesma resposta traz a contagem mais completa.
        for (a, b) in r.tokens.iter_mut().zip(tokens) {
            *a = a.max(b);
        }
        for b in campo(m, "content").as_array().into_iter().flatten() {
            if campo(b, "type") == "tool_use" && campo(b, "name") == "Skill" {
                if let Some(s) = campo(campo(b, "input"), "skill").as_str() {
                    let s = s.trim_start_matches('/').to_string();
                    if !r.skills.contains(&s) {
                        r.skills.push(s);
                    }
                }
            }
        }
    }
}

/// Decisões registradas, da mais antiga para a mais nova, com o arquivo girado na frente.
pub fn decisoes(c: &Caminhos) -> Vec<Value> {
    ["decisoes.jsonl.1", "decisoes.jsonl"]
        .iter()
        .filter_map(|n| fs::read(c.estado.join(n)).ok())
        .flat_map(|b| {
            String::from_utf8_lossy(&b)
                .lines()
                .filter_map(|l| serde_json::from_str(l).ok())
                .collect::<Vec<Value>>()
        })
        .collect()
}

/// De qual tarefa é cada resposta: a do subagente, ou a da última decisão da sessão até ali.
struct Donos {
    agentes: HashMap<String, String>,
    sessoes: HashMap<String, Vec<(i64, String)>>,
}

impl Donos {
    fn ler(c: &Caminhos) -> Self {
        let mut agentes = HashMap::new();
        for resumo in tarefas::listar(&c.tarefas, None, true) {
            let Some(id) = campo(&resumo, "id").as_str() else {
                continue;
            };
            let Some(t) = tarefas::ler(&c.tarefas, id) else {
                continue;
            };
            for s in campo(&t, "subagentes").as_array().into_iter().flatten() {
                if let Some(a) = campo(s, "agent_id").as_str() {
                    agentes.insert(a.to_string(), id.to_string());
                }
            }
        }
        let mut sessoes: HashMap<String, Vec<(i64, String)>> = HashMap::new();
        for d in decisoes(c) {
            if let (Some(s), Some(t), Some(em)) = (
                campo(&d, "session_id").as_str(),
                campo(&d, "tarefa_id").as_str(),
                campo(&d, "horario").as_str().and_then(ler_iso),
            ) {
                sessoes
                    .entry(s.into())
                    .or_default()
                    .push((em, t.to_string()));
            }
        }
        Self { agentes, sessoes }
    }

    fn de(&self, r: &Resposta) -> Option<&str> {
        if let Some(t) = self.agentes.get(&r.agente) {
            return Some(t);
        }
        self.sessoes
            .get(&r.sessao)?
            .iter()
            .rev()
            .find(|(em, _)| *em <= r.em)
            .map(|(_, t)| t.as_str())
    }
}

#[derive(Default, Clone)]
struct Soma {
    respostas: u64,
    tokens: [f64; 5],
    custo: f64,
    sem_preco: bool,
}

impl Soma {
    fn somar(&mut self, r: &Resposta, custo: Option<f64>) {
        self.respostas += 1;
        for (a, b) in self.tokens.iter_mut().zip(r.tokens) {
            *a += b;
        }
        self.custo += custo.unwrap_or(0.0);
        self.sem_preco |= custo.is_none();
    }

    fn json(&self) -> Value {
        json!({"respostas": self.respostas, "entrada": self.tokens[0],
               "cache_gravado": self.tokens[1] + self.tokens[2], "cache_lido": self.tokens[3],
               "saida": self.tokens[4], "custo_usd": (self.custo * 1e4).round() / 1e4,
               "custo_parcial": self.sem_preco})
    }
}

fn mil(t: f64) -> String {
    if t >= 1e6 {
        format!("{:.1}M", t / 1e6)
    } else if t >= 1e3 {
        format!("{:.0}k", t / 1e3)
    } else {
        format!("{t:.0}")
    }
}

pub fn comando(c: &Caminhos, config: &Value, dias: u32, todos: bool, em_json: bool) -> i32 {
    let desde = agora() - i64::from(dias) * DIA_S;
    let lidas = respostas(c, (!todos).then_some(c.projeto.as_path()), desde);
    let donos = Donos::ler(c);
    let precos = campo(campo(config, "gastos"), "precos");
    let mut grupos: [(&str, BTreeMap<String, Soma>); 4] = [
        ("dia", BTreeMap::new()),
        ("modelo", BTreeMap::new()),
        ("agente", BTreeMap::new()),
        ("tarefa", BTreeMap::new()),
    ];
    let mut total = Soma::default();
    for r in &lidas {
        let valor = custo(r, precos);
        total.somar(r, valor);
        let agente = if r.agente.is_empty() {
            "sessão principal"
        } else {
            &r.tipo_agente
        };
        let chaves = [
            dia_local(r.em),
            modelo_base(&r.modelo).to_string(),
            agente.to_string(),
            donos.de(r).unwrap_or("sem tarefa").to_string(),
        ];
        for ((_, g), chave) in grupos.iter_mut().zip(chaves) {
            g.entry(chave).or_default().somar(r, valor);
        }
    }
    if em_json {
        let mut saida = Map::new();
        saida.insert("total".into(), total.json());
        for (nome, g) in &grupos {
            let itens: Map<String, Value> = g.iter().map(|(k, s)| (k.clone(), s.json())).collect();
            saida.insert((*nome).into(), Value::Object(itens));
        }
        println!(
            "{}",
            roteador_nucleo::formato::recuado(&Value::Object(saida), 2)
        );
        return 0;
    }
    if lidas.is_empty() {
        println!("nenhuma resposta nos últimos {dias} dias");
        return 0;
    }
    println!("últimos {dias} dias; custo em US$ pela tabela da API (no plano por assinatura, é só referência)");
    for (nome, g) in &grupos {
        println!("\npor {nome}:");
        let mut linhas: Vec<(&String, &Soma)> = g.iter().collect();
        if *nome != "dia" {
            linhas.sort_by(|a, b| b.1.custo.total_cmp(&a.1.custo));
        }
        for (chave, s) in linhas {
            imprimir(chave, s);
        }
    }
    println!();
    imprimir("total", &total);
    if total.sem_preco {
        println!("* há modelo sem preço na tabela: acrescente em `gastos.precos` da configuração");
    }
    0
}

fn imprimir(chave: &str, s: &Soma) {
    println!(
        "  {chave:<28} {:>9.2}{} {:>6} respostas · entrada {} · cache gravado {} · lido {} · saída {}",
        s.custo,
        if s.sem_preco { "*" } else { " " },
        s.respostas,
        mil(s.tokens[0]),
        mil(s.tokens[1] + s.tokens[2]),
        mil(s.tokens[3]),
        mil(s.tokens[4])
    );
}

/// `catalogo enxugar`: propõe `name-only` às skills do usuário e do projeto que ninguém usou no
/// período. Só mostra; quem aplica é a pessoa. Skills de plugin não aceitam `skillOverrides`.
pub fn enxugar(c: &Caminhos, dias: u32) -> i32 {
    let desde = agora() - i64::from(dias) * DIA_S;
    let mut usadas: HashSet<String> = respostas(c, None, desde)
        .into_iter()
        .flat_map(|r| r.skills)
        .collect();
    for d in decisoes(c) {
        let recente = campo(&d, "horario")
            .as_str()
            .and_then(ler_iso)
            .is_some_and(|em| em >= desde);
        if let Some(s) = campo(&d, "skill").as_str().filter(|_| recente) {
            usadas.insert(s.to_string());
        }
    }
    let mut proposta = Map::new();
    let mut economia = 0;
    for a in crate::descoberta::claude_code(c).skills {
        let ajustavel = a.ferramenta && ["usuário", "projeto"].contains(&a.origem.as_str());
        if ajustavel
            && a.omitir.is_none()
            && !usadas.contains(&a.nome)
            && !crate::descoberta::com_ajuste(c, &a.nome)
            && !proposta.contains_key(&a.nome)
        {
            economia += a.descricao.chars().count();
            proposta.insert(a.nome, json!("name-only"));
        }
    }
    if proposta.is_empty() {
        println!("nada a enxugar: toda skill ajustável foi usada nos últimos {dias} dias ou já tem ajuste");
        return 0;
    }
    eprintln!(
        "{} skills sem uso nos últimos {dias} dias; ~{economia} caracteres de descrição a menos por sessão. \
         Elas continuam disponíveis pelo nome. Para aplicar, junte isto ao `.claude/settings.local.json`:",
        proposta.len()
    );
    println!(
        "{}",
        roteador_nucleo::formato::recuado(&json!({"skillOverrides": proposta}), 2)
    );
    0
}

#[cfg(test)]
mod testes {
    use super::*;

    fn resposta(modelo: &str, tokens: [f64; 5]) -> Resposta {
        Resposta {
            modelo: modelo.into(),
            tokens,
            ..Resposta::default()
        }
    }

    #[test]
    fn custo_pela_tabela_e_pela_configuracao() {
        let um = [1e6; 5];
        let c = |m: &str, t, p: Value| custo(&resposta(m, t), &p);
        assert_eq!(c("claude-opus-5-6", um, Value::Null), Some(37.2));
        assert_eq!(
            c("claude-sonnet-4-5-20250929", um, Value::Null),
            Some(28.05)
        );
        assert_eq!(c("claude-opus-5-6[1m]", um, Value::Null), Some(37.2));
        assert_eq!(c("outro", um, Value::Null), None);
        assert_eq!(c("outro", um, json!({"outro": [1, 1, 1, 1, 1]})), Some(5.0));
    }

    #[test]
    fn haiku_longo_custa_cinco_vezes_mais() {
        let c = |lido: f64| {
            custo(
                &resposta("claude-haiku-5-5", [0.0, 0.0, 0.0, lido, 0.0]),
                &Value::Null,
            )
            .unwrap_or(0.0)
                * 1e6
        };
        assert!((c(100_000.0) - 1_000.0).abs() < 1e-6);
        assert!((c(200_000.0) - 10_000.0).abs() < 1e-6);
    }
}
