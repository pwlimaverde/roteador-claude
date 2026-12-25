//! Catálogo de skills e agentes oferecido ao classificador.
//!
//! O usuário não precisa dizer onde guarda as skills. Ordem das fontes (a primeira vence um nome
//! repetido):
//!
//! 1. `catalogo.fontes`: `dotcontext` (`<catalogo>/skills/*/SKILL.md`, `<catalogo>/agents/*.md`
//!    com `type: agent`) e `claude` (`<raiz>/.claude/...`);
//! 2. `catalogo.pastas`: pastas quaisquer indicadas pelo usuário;
//! 3. `descoberta`: os locais que o Claude Code lê (organização, usuário, projeto e pastas-pai,
//!    plugins habilitados);
//! 4. `sessao`: a lista que o próprio Claude Code registrou na transcrição, que cobre o resto.
//!
//! `catalogo.descoberta: false` desliga 3 e 4. Sem cache: só o começo de cada arquivo é lido, e
//! um catálogo velho apontaria para skill que não existe mais.

use crate::caminhos::Caminhos;
use crate::descoberta::{self, Achado};
use crate::sessao;
use roteador_nucleo::config::fontes_catalogo;
use roteador_nucleo::json::{campo, verdadeiro};
use roteador_nucleo::mascarar::mascarar;
use roteador_nucleo::texto::{colapsar_espacos, splitlines, strip};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

const GENERAL_PURPOSE: &str =
    "Generic agent for research and multi-step tasks that fit no specialist";
const FONTES_CONHECIDAS: [&str; 2] = ["dotcontext", "claude"];

/// Começo do arquivo lido para achar o frontmatter e o início das instruções.
const COMECO: u64 = 32 * 1024;

fn comeco(caminho: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    fs::File::open(caminho)
        .ok()?
        .take(COMECO)
        .read_to_end(&mut bytes)
        .ok()?;
    let texto = String::from_utf8_lossy(&bytes);
    Some(texto.trim_start_matches('\u{feff}').to_string())
}

/// (frontmatter, corpo); sem frontmatter fechado, tudo é corpo.
fn partes(texto: &str) -> (&str, &str) {
    let fim = texto
        .strip_prefix("---")
        .and_then(|r| r.find("\n---"))
        .map(|i| i + 3);
    let Some(fim) = fim else {
        return ("", texto);
    };
    let corpo = texto[fim + 4..].split_once('\n').map_or("", |(_, c)| c);
    (&texto[3..fim], corpo)
}

/// Valor YAML de uma linha sem as aspas.
fn sem_aspas(valor: &str) -> String {
    if let Some(v) = valor.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        return v.replace("\\\"", "\"").replace("\\n", " ");
    }
    if let Some(v) = valor.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')) {
        return v.replace("''", "'");
    }
    valor.trim_matches('"').trim_matches('\'').to_string()
}

/// `chave: valor` do frontmatter YAML: texto na linha, entre aspas, em bloco (`>`/`|`) ou
/// continuado nas linhas recuadas seguintes (juntadas com espaço).
pub fn frontmatter(caminho: &Path) -> Map<String, Value> {
    comeco(caminho).map_or_else(Map::new, |t| campos(partes(&t).0))
}

fn campos(bloco: &str) -> Map<String, Value> {
    let mut dados = Map::new();
    let linhas = splitlines(bloco);
    let mut i = 0;
    while i < linhas.len() {
        let linha = linhas[i];
        i += 1;
        if linha.starts_with([' ', '\t', '#', '-']) {
            continue;
        }
        let Some((chave, valor)) = linha.split_once(':') else {
            continue;
        };
        let mut valor = strip(valor).to_string();
        if valor.starts_with(['>', '|']) && valor.len() <= 3 {
            valor.clear();
        }
        while let Some(seguinte) = linhas.get(i) {
            let vazia = strip(seguinte).is_empty();
            if !vazia && !seguinte.starts_with([' ', '\t']) {
                break;
            }
            if !vazia {
                if !valor.is_empty() {
                    valor.push(' ');
                }
                valor.push_str(strip(seguinte));
            }
            i += 1;
        }
        dados.insert(strip(chave).to_string(), json!(sem_aspas(&valor)));
    }
    dados
}

/// Começo das instruções de uma skill, para o classificador reler as finalistas.
pub fn trecho(caminho: &Path, limite: usize) -> String {
    let texto = comeco(caminho).unwrap_or_default();
    let corpo = mascarar(&colapsar_espacos(partes(&texto).1));
    corpo.trim().chars().take(limite).collect()
}

/// `description` + `when_to_use`; sem descrição, o primeiro parágrafo do corpo (como o Claude
/// Code faz).
pub fn descrever(caminho: &Path) -> (Map<String, Value>, String) {
    let texto = comeco(caminho).unwrap_or_default();
    let (cabeca, corpo) = partes(&texto);
    let meta = campos(cabeca);
    let t = |k: &str| meta.get(k).and_then(Value::as_str).unwrap_or("");
    let mut descricao = [t("description"), t("when_to_use")]
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if descricao.is_empty() {
        descricao = corpo
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with(['#', '<', '!']))
            .unwrap_or("")
            .to_string();
    }
    (meta, mascarar(&colapsar_espacos(&descricao)).trim().into())
}

/// Entradas de `pasta` (ocultas incluídas), ordenadas pelo nome.
pub fn entradas(pasta: &Path) -> Vec<(String, PathBuf)> {
    let Ok(lista) = fs::read_dir(pasta) else {
        return Vec::new();
    };
    let mut saida: Vec<(String, PathBuf)> = lista
        .flatten()
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
        .collect();
    saida.sort_by(|a, b| a.0.cmp(&b.0));
    saida
}

/// `sorted(pasta.glob("*/SKILL.md"))`.
pub fn arquivos_skill(pasta: &Path) -> Vec<(String, PathBuf)> {
    entradas(pasta)
        .into_iter()
        .filter(|(_, p)| p.is_dir())
        .map(|(n, p)| (n, p.join("SKILL.md")))
        .filter(|(_, p)| p.exists())
        .collect()
}

/// `sorted(pasta.glob("*.md"))`.
fn arquivos_agente(pasta: &Path) -> Vec<PathBuf> {
    entradas(pasta)
        .into_iter()
        .filter(|(n, _)| n.ends_with(".md"))
        .map(|(_, p)| p)
        .collect()
}

pub struct CatalogoArquivos {
    pub fontes: Vec<String>,
    dir_catalogo: PathBuf,
    raiz: PathBuf,
}

impl CatalogoArquivos {
    pub fn novo(fontes: &[String], dir_catalogo: &Path, raiz: &Path) -> Self {
        let mut fontes: Vec<String> = fontes
            .iter()
            .filter(|f| FONTES_CONHECIDAS.contains(&f.as_str()))
            .cloned()
            .collect();
        if fontes.is_empty() {
            fontes.push("dotcontext".into());
        }
        CatalogoArquivos {
            fontes,
            dir_catalogo: dir_catalogo.to_path_buf(),
            raiz: raiz.to_path_buf(),
        }
    }

    /// (pasta de skills, pasta de agentes, exige `type: agent`).
    fn pastas(&self, fonte: &str) -> (PathBuf, PathBuf, bool) {
        if fonte == "claude" {
            let base = self.raiz.join(".claude");
            return (base.join("skills"), base.join("agents"), false);
        }
        (
            self.dir_catalogo.join("skills"),
            self.dir_catalogo.join("agents"),
            true,
        )
    }

    /// Pastas de skills das fontes ativas, na ordem de precedência.
    pub fn pastas_de_skills(&self) -> Vec<PathBuf> {
        self.fontes.iter().map(|f| self.pastas(f).0).collect()
    }

    pub fn skills(&self) -> Map<String, Value> {
        let mut saida = Map::new();
        for fonte in &self.fontes {
            for (nome, caminho) in arquivos_skill(&self.pastas(fonte).0) {
                let meta = frontmatter(&caminho);
                if let Some(desc) = meta
                    .get("description")
                    .and_then(Value::as_str)
                    .filter(|d| !d.is_empty())
                {
                    saida.entry(nome).or_insert(json!(desc));
                }
            }
        }
        saida
    }

    /// nome -> (descrição, arquivo).
    fn agentes(&self) -> Vec<(String, (String, PathBuf))> {
        let mut saida: Vec<(String, (String, PathBuf))> = Vec::new();
        for fonte in &self.fontes {
            let (_, pasta, exige_tipo) = self.pastas(fonte);
            for caminho in arquivos_agente(&pasta) {
                let meta = frontmatter(&caminho);
                let t = |k: &str| meta.get(k).and_then(Value::as_str).unwrap_or("");
                if exige_tipo && t("type") != "agent" {
                    continue;
                }
                let nome = t("name").to_string();
                if !nome.is_empty() && !saida.iter().any(|(n, _)| *n == nome) {
                    saida.push((nome, (t("description").to_string(), caminho)));
                }
            }
        }
        saida
    }
}

/// Onde uma skill ou um agente foi achado e como usá-lo.
fn local(a: &Achado) -> Value {
    json!({
        "origem": a.origem,
        "caminho": a.caminho.as_ref().map(|p| p.to_string_lossy()),
        "ferramenta": a.ferramenta,
        // Só pesa nos agentes: pasta indicada pelo usuário, que o Claude Code não carrega.
        "por_arquivo": !a.ferramenta && a.origem != "biblioteca",
    })
}

#[derive(Default)]
struct Montagem {
    itens: Map<String, Value>,
    locais: Map<String, Value>,
    omitidos: Map<String, Value>,
    descricoes: HashMap<String, String>,
}

impl Montagem {
    fn fixo(&mut self, nome: &str, descricao: &Value, origem: &str, caminho: Option<PathBuf>) {
        if self.itens.contains_key(nome) {
            return;
        }
        let texto = descricao.as_str().unwrap_or("");
        self.descricoes
            .entry(texto.to_string())
            .or_insert_with(|| nome.to_string());
        self.itens.insert(nome.into(), descricao.clone());
        let a = Achado {
            nome: nome.into(),
            descricao: String::new(),
            origem: origem.into(),
            caminho,
            ferramenta: false,
            omitir: None,
        };
        self.locais.insert(nome.into(), local(&a));
    }

    fn achado(&mut self, a: &Achado) {
        // Nome já omitido só volta se a própria sessão o listar.
        if self.itens.contains_key(&a.nome)
            || (self.omitidos.contains_key(&a.nome) && a.origem != "sessão")
        {
            return;
        }
        // Cópias da mesma skill (ex.: a do plugin e a sincronizada do claude.ai) dividiriam as
        // chances entre si e nenhuma passaria do mínimo.
        let motivo = a.omitir.clone().or_else(|| {
            (!a.descricao.is_empty())
                .then(|| self.descricoes.get(&a.descricao))
                .flatten()
                .map(|outra| format!("cópia de `{outra}`"))
        });
        if let Some(motivo) = motivo {
            self.omitidos
                .entry(a.nome.clone())
                .or_insert(json!({"motivo": motivo, "origem": a.origem}));
            return;
        }
        self.omitidos.shift_remove(&a.nome);
        if !a.descricao.is_empty() {
            self.descricoes.insert(a.descricao.clone(), a.nome.clone());
        }
        self.itens.insert(a.nome.clone(), json!(a.descricao));
        self.locais.insert(a.nome.clone(), local(a));
    }
}

/// Nome do próprio roteador (plugin, comandos e skill de uso): nunca é a resposta certa.
fn do_roteador(nome: &str) -> bool {
    nome == "roteador" || nome.starts_with("roteador:")
}

/// Catálogo da mensagem: `skills` e `especialistas` (nome -> descrição), de onde cada um veio
/// (`locais_skills`, `locais_agentes`) e o que ficou de fora, com o motivo.
/// `entrada` é o evento do gancho (traz a transcrição da sessão).
pub fn catalogo(c: &Caminhos, config: &Value, entrada: Option<&Value>) -> Value {
    let conf = campo(config, "catalogo");
    let descobrir = campo(conf, "descoberta").as_bool() != Some(false);
    let mut fonte = CatalogoArquivos::novo(&fontes_catalogo(config), &c.catalogo, &c.raiz);
    if descobrir {
        // `.claude/` do projeto entra pela descoberta, que respeita o que o Claude Code carrega.
        fonte.fontes.retain(|f| f != "claude");
    }
    let (mut skills, mut agentes) = (Montagem::default(), Montagem::default());
    for (nome, descricao) in &fonte.skills() {
        let caminho = fonte
            .pastas_de_skills()
            .into_iter()
            .map(|p| p.join(nome).join("SKILL.md"))
            .find(|p| p.is_file());
        skills.fixo(nome, descricao, "biblioteca", caminho);
    }
    for (nome, (descricao, caminho)) in &fonte.agentes() {
        agentes.fixo(nome, &json!(descricao), "biblioteca", Some(caminho.clone()));
    }
    for pasta in campo(conf, "pastas").as_array().into_iter().flatten() {
        let Some(pasta) = pasta.as_str().filter(|p| !p.trim().is_empty()) else {
            continue;
        };
        let (s, a) = descoberta::pasta_livre(&crate::caminhos::do_texto(&c.raiz, pasta));
        s.iter().for_each(|x| skills.achado(x));
        a.iter().for_each(|x| agentes.achado(x));
    }
    if descobrir {
        let lista = sessao::lista(&c.estado, entrada);
        let mut achados = descoberta::claude_code(c);
        // Com a lista desta sessão em mãos, o que o Claude Code não carregou não pode ser usado
        // pela ferramenta Skill nem como `subagent_type`.
        let ausente = |mapa: &Option<Map<String, Value>>, nome: &str| {
            lista.atual && mapa.as_ref().is_some_and(|m| !m.contains_key(nome))
        };
        for a in &mut achados.skills {
            if a.omitir.is_none() && ausente(&lista.skills, &a.nome) {
                a.omitir = Some("não carregada nesta sessão".into());
            }
        }
        for a in &mut achados.agentes {
            if ausente(&lista.agentes, &a.nome) {
                a.omitir = Some("não carregado nesta sessão".into());
            }
        }
        for (mapa, montagem, embutidos) in [
            (&lista.skills, &mut achados.skills, &[][..]),
            (&lista.agentes, &mut achados.agentes, &lista.embutidos[..]),
        ] {
            for (nome, descricao) in mapa.iter().flatten() {
                montagem.push(Achado {
                    nome: nome.clone(),
                    descricao: mascarar(&colapsar_espacos(descricao.as_str().unwrap_or("")))
                        .trim()
                        .to_string(),
                    origem: "sessão".into(),
                    caminho: None,
                    ferramenta: true,
                    omitir: embutidos
                        .contains(nome)
                        .then(|| "agente embutido do Claude Code".into()),
                });
            }
        }
        for a in achados.skills.iter().filter(|a| !do_roteador(&a.nome)) {
            skills.achado(a);
        }
        achados.agentes.iter().for_each(|a| agentes.achado(a));
        // Agente que só existe como arquivo da biblioteca: o Claude Code não o conhece, e o
        // papel dele é lido por um `general-purpose`.
        if lista.atual {
            if let Some(carregados) = &lista.agentes {
                for (nome, l) in agentes.locais.iter_mut() {
                    if !carregados.contains_key(nome) {
                        l["por_arquivo"] = json!(true);
                    }
                }
            }
        }
    }
    agentes
        .itens
        .insert("general-purpose".into(), json!(GENERAL_PURPOSE));
    agentes.locais.shift_remove("general-purpose");
    // Como o caminho aparece nos textos: relativo ao projeto quando está dentro dele.
    for l in skills
        .locais
        .values_mut()
        .chain(agentes.locais.values_mut())
    {
        if let Some(caminho) = campo(l, "caminho").as_str().map(PathBuf::from) {
            l["exibir"] = json!(c.relativa(&caminho));
        }
    }
    json!({
        "skills": skills.itens,
        "especialistas": agentes.itens,
        "locais_skills": skills.locais,
        "locais_agentes": agentes.locais,
        "skills_omitidas": skills.omitidos,
        "agentes_omitidos": agentes.omitidos,
    })
}

/// Um agente que o Claude Code não carregou: caminho do papel, para outro agente seguir.
pub fn papel_por_arquivo<'a>(cat: &'a Value, nome: &str) -> Option<&'a str> {
    let l = campo(campo(cat, "locais_agentes"), nome);
    let caminho = campo(l, "exibir").as_str()?;
    verdadeiro(campo(l, "por_arquivo")).then_some(caminho)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn yaml_do_frontmatter() {
        let m = campos(
            "\nname: x\ndescription: >\n  Faz isto\n  e aquilo: sim\n\n  e mais\nlicense: MIT\n\
             citada: \"diz \\\"oi\\\"\"\nsimples: 'd''água'\nlonga: começa\n  continua\n\
             lista:\n  - a\n  - b\nsolta:\n- c\nfim: 1",
        );
        assert_eq!(m["description"], "Faz isto e aquilo: sim e mais");
        assert_eq!(m["license"], "MIT");
        assert_eq!(m["citada"], "diz \"oi\"");
        assert_eq!(m["simples"], "d'água");
        assert_eq!(m["longa"], "começa continua");
        assert_eq!(m["fim"], "1");
        assert_eq!(partes("---\na: 1\n---\ncorpo\n"), ("\na: 1", "corpo\n"));
        assert_eq!(partes("sem cabeçalho"), ("", "sem cabeçalho"));
    }
}
