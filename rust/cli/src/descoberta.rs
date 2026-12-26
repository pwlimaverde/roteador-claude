//! Acha skills e agentes nos locais que o Claude Code lê e em pastas indicadas pelo usuário.
//!
//! Locais e nomes: code.claude.com/docs/en/skills, sub-agents e plugins-reference.

use crate::armazem::ler_json;
use crate::caminhos::Caminhos;
use crate::catalogo::{arquivos_skill, descrever, entradas, frontmatter};
use roteador_nucleo::json::campo;
use serde_json::{Map, Value};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Achado {
    /// Nome que a ferramenta Skill ou `subagent_type` recebe.
    pub nome: String,
    pub descricao: String,
    pub origem: String,
    pub caminho: Option<PathBuf>,
    /// Carregado pelo Claude Code (senão, é um arquivo a ler e seguir).
    pub ferramenta: bool,
    /// Motivo para não oferecer ao classificador.
    pub omitir: Option<String>,
    /// Omitida, mas o usuário ainda pode pedi-la pelo nome (`$skill`).
    pub explicita: bool,
}

#[derive(Default)]
pub struct Achados {
    pub skills: Vec<Achado>,
    pub agentes: Vec<Achado>,
}

/// Profundidade máxima da busca por agentes em subpastas.
const NIVEIS: usize = 4;

fn texto<'a>(m: &'a Map<String, Value>, chave: &str) -> &'a str {
    m.get(chave).and_then(Value::as_str).unwrap_or("")
}

pub const MOTIVO_MANUAL: &str = "só o usuário a chama (disable-model-invocation)";

/// O autor proibiu o disparo automático.
pub fn so_manual(meta: &Map<String, Value>) -> bool {
    texto(meta, "disable-model-invocation") == "true"
}

fn skill(arquivo: &Path, reserva: &str, prefixo: &str, origem: &str, ferramenta: bool) -> Achado {
    let (meta, descricao) = descrever(arquivo);
    let nome = match texto(&meta, "name") {
        "" => reserva,
        n => n,
    };
    let manual = so_manual(&meta);
    // O Claude Code não repete o prefixo do plugin que já está no `name`.
    let nome = if nome.starts_with(prefixo) {
        nome.to_string()
    } else {
        format!("{prefixo}{nome}")
    };
    Achado {
        nome,
        descricao,
        origem: origem.into(),
        caminho: Some(arquivo.to_path_buf()),
        // A ferramenta Skill recusa a de uso manual: num pedido explícito, ela é lida do arquivo.
        ferramenta: ferramenta && !manual,
        omitir: manual.then(|| MOTIVO_MANUAL.into()),
        explicita: manual,
    }
}

fn skills_da_pasta(pasta: &Path, prefixo: &str, origem: &str, ferramenta: bool) -> Vec<Achado> {
    arquivos_skill(pasta)
        .iter()
        .map(|(nome, arquivo)| skill(arquivo, nome, prefixo, origem, ferramenta))
        .collect()
}

/// Comandos (`commands/*.md`), o formato antigo de skill.
fn comandos(pasta: &Path, prefixo: &str, origem: &str) -> Vec<Achado> {
    entradas(pasta)
        .iter()
        .filter(|(_, p)| p.is_file())
        .filter_map(|(nome, p)| Some((nome.strip_suffix(".md")?, p)))
        .map(|(nome, p)| {
            let mut a = skill(p, nome, prefixo, origem, true);
            a.nome = format!("{prefixo}{nome}");
            a
        })
        .collect()
}

/// Agentes de `pasta` e subpastas. O nome vem do `name`; num plugin, com as subpastas na frente
/// (`plugin:sub:nome`). Sem `name`, o arquivo é documentação.
fn agentes_da_pasta(pasta: &Path, prefixo: &str, origem: &str, plugin: bool) -> Vec<Achado> {
    fn descer(
        pasta: &Path,
        prefixo: &str,
        origem: &str,
        plugin: bool,
        nivel: usize,
        saida: &mut Vec<Achado>,
    ) {
        for (nome, p) in entradas(pasta) {
            if p.is_dir() {
                if nivel < NIVEIS && !nome.starts_with('.') {
                    let dentro = if plugin {
                        format!("{prefixo}{nome}:")
                    } else {
                        prefixo.to_string()
                    };
                    descer(&p, &dentro, origem, plugin, nivel + 1, saida);
                }
            } else if nome.ends_with(".md") {
                saida.extend(agente(&p, prefixo, origem));
            }
        }
    }
    let mut saida = Vec::new();
    descer(pasta, prefixo, origem, plugin, 0, &mut saida);
    saida
}

fn agente(arquivo: &Path, prefixo: &str, origem: &str) -> Option<Achado> {
    let meta = frontmatter(arquivo);
    let nome = texto(&meta, "name");
    if nome.is_empty() {
        return None;
    }
    Some(Achado {
        nome: format!("{prefixo}{nome}"),
        descricao: descrever(arquivo).1,
        origem: origem.into(),
        caminho: Some(arquivo.to_path_buf()),
        ferramenta: true,
        omitir: None,
        explicita: false,
    })
}

/// Pasta indicada em `catalogo.pastas`: ela mesma uma skill, uma coleção de skills
/// (`<pasta>/<skill>/SKILL.md`) ou uma raiz com `skills/` e `agents/`. O Claude Code não carrega
/// nada daqui: a skill e o papel do agente são lidos pelo caminho.
pub fn pasta_livre(pasta: &Path) -> (Vec<Achado>, Vec<Achado>) {
    let origem = format!("pasta {}", pasta.display());
    let nome = pasta
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut skills = Vec::new();
    let sozinha = pasta.join("SKILL.md");
    if sozinha.is_file() {
        skills.push(skill(&sozinha, &nome, "", &origem, false));
    }
    skills.extend(skills_da_pasta(pasta, "", &origem, false));
    skills.extend(skills_da_pasta(&pasta.join("skills"), "", &origem, false));
    let mut agentes = agentes_da_pasta(&pasta.join("agents"), "", &origem, false);
    if nome == "agents" {
        agentes.extend(agentes_da_pasta(pasta, "", &origem, false));
    }
    for a in &mut agentes {
        a.ferramenta = false;
    }
    (skills, agentes)
}

/// Pasta de configuração imposta pela organização.
fn da_organizacao() -> PathBuf {
    PathBuf::from(if cfg!(windows) {
        "C:\\Program Files\\ClaudeCode"
    } else if cfg!(target_os = "macos") {
        "/Library/Application Support/ClaudeCode"
    } else {
        "/etc/claude-code"
    })
}

/// O projeto e as pastas-pai até a raiz do repositório (sem repositório, só o projeto).
fn pastas_do_projeto(c: &Caminhos) -> Vec<PathBuf> {
    let topo = c.raiz.ancestors().find(|p| p.join(".git").exists());
    match topo {
        Some(topo) => c
            .raiz
            .ancestors()
            .take_while(|p| p.starts_with(topo))
            .map(Path::to_path_buf)
            .collect(),
        None => vec![c.raiz.clone()],
    }
}

/// Configurações do Claude Code, da menor para a maior precedência.
fn configuracoes(c: &Caminhos, projeto: &[PathBuf]) -> Vec<Value> {
    let mut arquivos = vec![c.claude_usuario.join("settings.json")];
    for nome in ["settings.json", "settings.local.json"] {
        arquivos.extend(projeto.iter().rev().map(|p| p.join(".claude").join(nome)));
    }
    arquivos.push(da_organizacao().join("managed-settings.json"));
    arquivos.iter().filter_map(|a| ler_json(a)).collect()
}

/// Mapa `chave` das configurações, com a de maior precedência vencendo.
fn juntar(configuracoes: &[Value], chave: &str) -> Map<String, Value> {
    let mut saida = Map::new();
    for c in configuracoes {
        if let Some(m) = campo(c, chave).as_object() {
            saida.extend(m.clone());
        }
    }
    saida
}

/// Caminhos de um campo do `plugin.json` (texto ou lista), só dentro do plugin.
fn declarados(manifesto: &Value, chave: &str, raiz: &Path) -> Option<Vec<PathBuf>> {
    let valor = campo(manifesto, chave);
    let lista: Vec<&str> = match valor {
        Value::String(s) => vec![s],
        Value::Array(l) => l.iter().filter_map(Value::as_str).collect(),
        _ => return None,
    };
    Some(
        lista
            .into_iter()
            .map(Path::new)
            .filter(|p| {
                p.components()
                    .all(|x| matches!(x, Component::CurDir | Component::Normal(_)))
            })
            .map(|p| raiz.join(p).components().collect())
            .collect(),
    )
}

fn do_plugin(raiz: &Path, reserva: &str) -> Achados {
    let manifesto =
        ler_json(&raiz.join(".claude-plugin").join("plugin.json")).unwrap_or(Value::Null);
    let nome = campo(&manifesto, "name").as_str().unwrap_or(reserva);
    let (prefixo, origem) = (format!("{nome}:"), format!("plugin {nome}"));
    let mut saida = Achados::default();
    let extras = declarados(&manifesto, "skills", raiz);
    let avulsa = raiz.join("SKILL.md");
    // `skills` soma à pasta padrão; `commands` e `agents` a substituem.
    if avulsa.is_file() && extras.is_none() && !raiz.join("skills").is_dir() {
        saida
            .skills
            .push(skill(&avulsa, nome, &prefixo, &origem, true));
    }
    for pasta in std::iter::once(raiz.join("skills")).chain(extras.into_iter().flatten()) {
        let direta = pasta.join("SKILL.md");
        if direta.is_file() {
            let reserva = pasta
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| nome.to_string());
            saida
                .skills
                .push(skill(&direta, &reserva, &prefixo, &origem, true));
        }
        saida
            .skills
            .extend(skills_da_pasta(&pasta, &prefixo, &origem, true));
    }
    for alvo in
        declarados(&manifesto, "commands", raiz).unwrap_or_else(|| vec![raiz.join("commands")])
    {
        if alvo.is_file() {
            if let Some(n) = alvo.file_stem().map(|n| n.to_string_lossy().into_owned()) {
                let mut a = skill(&alvo, &n, &prefixo, &origem, true);
                a.nome = format!("{prefixo}{n}");
                saida.skills.push(a);
            }
        } else {
            saida.skills.extend(comandos(&alvo, &prefixo, &origem));
        }
    }
    for alvo in declarados(&manifesto, "agents", raiz).unwrap_or_else(|| vec![raiz.join("agents")])
    {
        if alvo.is_file() {
            saida.agentes.extend(agente(&alvo, &prefixo, &origem));
        } else {
            saida
                .agentes
                .extend(agentes_da_pasta(&alvo, &prefixo, &origem, true));
        }
    }
    saida
}

/// Pastas dos plugins instalados e habilitados para este projeto: (pasta, nome do plugin).
fn plugins(c: &Caminhos, habilitados: &Map<String, Value>) -> Vec<(PathBuf, String)> {
    let registro = ler_json(
        &c.claude_usuario
            .join("plugins")
            .join("installed_plugins.json"),
    )
    .unwrap_or(Value::Null);
    let mut saida = Vec::new();
    for (id, instalacoes) in campo(&registro, "plugins")
        .as_object()
        .into_iter()
        .flatten()
    {
        if habilitados.get(id).and_then(Value::as_bool) != Some(true) {
            continue;
        }
        let deste_projeto = |i: &&Value| match campo(i, "projectPath").as_str() {
            Some(p) => c.raiz.starts_with(p) || c.projeto.starts_with(p),
            None => true,
        };
        let pasta = instalacoes
            .as_array()
            .into_iter()
            .flatten()
            .filter(deste_projeto)
            .filter_map(|i| campo(i, "installPath").as_str())
            .map(PathBuf::from)
            .find(|p| p.is_dir());
        if let Some(pasta) = pasta {
            let nome = id.split('@').next().unwrap_or(id).to_string();
            saida.push((pasta, nome));
        }
    }
    saida
}

/// A skill já tem um `skillOverrides` em alguma configuração.
pub fn com_ajuste(c: &Caminhos, nome: &str) -> bool {
    juntar(&configuracoes(c, &pastas_do_projeto(c)), "skillOverrides").contains_key(nome)
}

/// Tudo que o Claude Code carrega dos locais documentados. Em nome repetido vence a primeira
/// ocorrência, na precedência dele: organização, usuário e projeto (nos agentes, o projeto vem
/// antes do usuário); os plugins têm prefixo próprio.
pub fn claude_code(c: &Caminhos) -> Achados {
    let projeto = pastas_do_projeto(c);
    let configuracoes = configuracoes(c, &projeto);
    let ajustes = juntar(&configuracoes, "skillOverrides");
    let organizacao = (da_organizacao().join(".claude"), "organização");
    let usuario = (c.claude_usuario.clone(), "usuário");
    let do_projeto: Vec<(PathBuf, &str)> = projeto
        .iter()
        .map(|p| (p.join(".claude"), "projeto"))
        // Projeto na pasta pessoal: `~/.claude` já entrou como usuário.
        .filter(|(p, _)| *p != c.claude_usuario)
        .collect();
    let mut bases = vec![organizacao.clone(), usuario.clone()];
    bases.extend(do_projeto.clone());

    let mut saida = Achados::default();
    for (base, origem) in &bases {
        saida
            .skills
            .extend(skills_da_pasta(&base.join("skills"), "", origem, true));
    }
    for (base, origem) in &bases {
        saida
            .skills
            .extend(comandos(&base.join("commands"), "", origem));
    }
    for a in &mut saida.skills {
        if let Some(ajuste @ ("off" | "user-invocable-only")) =
            ajustes.get(&a.nome).and_then(Value::as_str)
        {
            a.omitir = Some(format!("skillOverrides: {ajuste}"));
            a.explicita = ajuste != "off";
            a.ferramenta = false;
        }
    }
    let mut bases = vec![organizacao];
    bases.extend(do_projeto);
    bases.push(usuario);
    for (base, origem) in &bases {
        saida
            .agentes
            .extend(agentes_da_pasta(&base.join("agents"), "", origem, false));
    }
    for (pasta, nome) in plugins(c, &juntar(&configuracoes, "enabledPlugins")) {
        let p = do_plugin(&pasta, &nome);
        saida.skills.extend(p.skills);
        saida.agentes.extend(p.agentes);
    }
    saida
}
