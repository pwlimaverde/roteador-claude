//! Catálogo de skills e especialistas lido de arquivos, com cache invalidado pelo mtime.
//!
//! Fontes `dotcontext`
//! (`<catalogo>/skills/*/SKILL.md`, `<catalogo>/agents/*.md` com `type: agent`) e `claude`
//! (`<raiz>/.claude/...`); a primeira fonte vence um nome repetido. Cache em
//! `<estado>/catalogo.json` (a assinatura é o maior mtime).

use roteador_nucleo::formato;
use roteador_nucleo::json::campo;
use roteador_nucleo::texto::{splitlines, strip};
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const GENERAL_PURPOSE: &str =
    "Generic agent for research and multi-step tasks that fit no specialist";
const FONTES_CONHECIDAS: [&str; 2] = ["dotcontext", "claude"];

/// `chave: valor` do frontmatter YAML simples.
pub fn frontmatter(caminho: &Path) -> Map<String, Value> {
    let mut dados = Map::new();
    let Ok(texto) = fs::read_to_string(caminho) else {
        return dados;
    };
    if !texto.starts_with("---") {
        return dados;
    }
    let Some(fim) = texto.get(3..).and_then(|r| r.find("\n---")).map(|i| i + 3) else {
        return dados;
    };
    for linha in splitlines(&texto[3..fim]) {
        if !linha.contains(':') || linha.starts_with([' ', '\t', '#']) {
            continue;
        }
        let (chave, valor) = linha.split_once(':').unwrap_or((linha, ""));
        let valor = strip(valor).trim_matches('"').trim_matches('\'');
        dados.insert(strip(chave).to_string(), json!(valor));
    }
    dados
}

/// Entradas de `pasta` (ocultas incluídas), ordenadas pelo nome.
fn entradas(pasta: &Path) -> Vec<(String, PathBuf)> {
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
fn arquivos_skill(pasta: &Path) -> Vec<(String, PathBuf)> {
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

fn mtime(caminho: &Path) -> Option<f64> {
    let d = fs::metadata(caminho)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?;
    // Conta fixa, para a assinatura do cache ser estável: segundos + nanossegundos * 1e-9.
    Some(d.as_secs() as f64 + f64::from(d.subsec_nanos()) * 1e-9)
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

    /// Maior mtime dos arquivos e das pastas de skills.
    pub fn assinatura(&self) -> f64 {
        let mut valores = Vec::new();
        for fonte in &self.fontes {
            let (skills, agentes, _) = self.pastas(fonte);
            for (_, p) in arquivos_skill(&skills) {
                valores.extend(mtime(&p));
            }
            for p in arquivos_agente(&agentes) {
                valores.extend(mtime(&p));
            }
        }
        for fonte in &self.fontes {
            let pasta = self.pastas(fonte).0;
            if pasta.exists() {
                valores.extend(mtime(&pasta));
            }
        }
        valores.into_iter().fold(0.0, f64::max)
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

    pub fn especialistas(&self) -> Map<String, Value> {
        let mut saida = Map::new();
        for fonte in &self.fontes {
            let (_, pasta, exige_tipo) = self.pastas(fonte);
            for caminho in arquivos_agente(&pasta) {
                let meta = frontmatter(&caminho);
                if exige_tipo && meta.get("type").and_then(Value::as_str) != Some("agent") {
                    continue;
                }
                if let Some(nome) = meta
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|n| !n.is_empty())
                {
                    let desc = meta.get("description").cloned().unwrap_or(json!(""));
                    saida.entry(nome.to_string()).or_insert(desc);
                }
            }
        }
        saida.insert("general-purpose".into(), json!(GENERAL_PURPOSE));
        saida
    }
}

/// Skills e especialistas, com o cache `catalogo.json`.
pub fn catalogo(fontes: &[String], dir_catalogo: &Path, raiz: &Path, dir_estado: &Path) -> Value {
    let fonte = CatalogoArquivos::novo(fontes, dir_catalogo, raiz);
    let assinatura = fonte.assinatura();
    let arq = dir_estado.join("catalogo.json");
    if let Some(cache) = fs::read_to_string(&arq)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    {
        let fontes_cache = match campo(&cache, "fontes") {
            Value::Null if cache.get("fontes").is_none() => json!(["dotcontext"]),
            outro => outro.clone(),
        };
        let mesma = campo(&cache, "assinatura").as_f64() == Some(assinatura)
            && fontes_cache == json!(fonte.fontes);
        if mesma && cache.get("skills").is_some_and(Value::is_object) {
            return cache;
        }
    }
    let dados = json!({
        "assinatura": assinatura,
        "fontes": fonte.fontes,
        "skills": fonte.skills(),
        "especialistas": fonte.especialistas(),
    });
    if fs::create_dir_all(dir_estado).is_ok() {
        let _ = fs::write(&arq, formato::compacto(&dados));
    }
    dados
}
