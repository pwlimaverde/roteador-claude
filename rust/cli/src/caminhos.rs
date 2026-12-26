//! Caminhos do projeto
//! (variável de ambiente primeiro; sem ela, o layout do plugin a partir de
//! `CLAUDE_PROJECT_DIR` ou da pasta atual).

use std::env;
use std::path::{Path, PathBuf};

/// Variável de ambiente como caminho: valor sem espaços nas pontas e `~` expandido.
pub fn var(nome: &str) -> Option<PathBuf> {
    let valor = env::var(nome).ok()?;
    let valor = valor.trim();
    if valor.is_empty() {
        return None;
    }
    Some(expandir_til(valor).components().collect())
}

fn expandir_til(valor: &str) -> PathBuf {
    let pessoal = || {
        env::var_os("HOME")
            .or_else(|| env::var_os("USERPROFILE"))
            .map(PathBuf::from)
    };
    let resto = if valor == "~" {
        Some("")
    } else {
        valor
            .strip_prefix("~/")
            .or_else(|| valor.strip_prefix("~\\"))
    };
    match (resto, pessoal()) {
        (Some(""), Some(h)) => h,
        (Some(r), Some(h)) => h.join(r),
        _ => PathBuf::from(valor),
    }
}

/// Caminho escrito na configuração: `~` expandido e, se relativo, a partir de `base`.
pub fn do_texto(base: &Path, texto: &str) -> PathBuf {
    base.join(expandir_til(texto.trim())).components().collect()
}

#[derive(Clone)]
pub struct Caminhos {
    pub projeto: PathBuf,
    /// `ROTEADOR_HOME` (padrão `<projeto>/.claude`).
    pub home: PathBuf,
    pub estado: PathBuf,
    pub config: Option<PathBuf>,
    pub tarefas: PathBuf,
    pub continuidade: PathBuf,
    /// `ROTEADOR_RAIZ` (padrão: o projeto).
    pub raiz: PathBuf,
    /// `ROTEADOR_CATALOGO` (padrão `<raiz>/.context`).
    pub catalogo: PathBuf,
    /// `ROTEADOR_RAIZ_REPOSITORIO` (padrão: a raiz git do projeto, senão o projeto).
    pub raiz_repositorio: PathBuf,
    /// `ROTEADOR_EXECUCAO_DIR` (padrão `<estado>/execucao`).
    pub execucao: PathBuf,
    /// `CLAUDE_CONFIG_DIR` (padrão `~/.claude`).
    pub claude_usuario: PathBuf,
}

/// Primeira pasta, de `pasta` para cima, que tem `.git`.
fn raiz_git(pasta: &Path) -> Option<PathBuf> {
    pasta
        .ancestors()
        .find(|p| p.join(".git").exists())
        .map(Path::to_path_buf)
}

/// Executável em uso. No Linux, um binário trocado durante a execução aparece com o sufixo
/// ` (deleted)`: o caminho sem ele é o do binário novo, que é o que deve ser chamado depois.
fn executavel() -> String {
    env::current_exe()
        .map(|p| {
            let texto = exibir(&p);
            texto
                .strip_suffix(" (deleted)")
                .map(str::to_string)
                .unwrap_or(texto)
        })
        .unwrap_or_else(|_| "roteador".into())
}

/// Caminho real (links e nomes curtos resolvidos); o próprio, se não existir. No Windows o
/// `canonicalize` devolve o prefixo `\\?\`, que nunca casa com o `C:\...` do Claude Code.
pub fn real(p: &Path) -> PathBuf {
    let Ok(real) = p.canonicalize() else {
        return p.to_path_buf();
    };
    match real.to_str().and_then(|t| t.strip_prefix(r"\\?\")) {
        // `\\?\UNC\servidor\pasta` só é equivalente a `\\servidor\pasta`.
        Some(resto) => match resto.strip_prefix(r"UNC\") {
            Some(rede) => PathBuf::from(format!(r"\\{rede}")),
            None => PathBuf::from(resto),
        },
        None => real,
    }
}

/// Caminho para textos e comandos: sem o prefixo `\\?\` do Windows e, lá, com `/` (que o Git
/// Bash e o PowerShell aceitam sem escape).
pub fn exibir(p: &Path) -> String {
    let texto = p.to_string_lossy().into_owned();
    if cfg!(windows) {
        texto.trim_start_matches(r"\\?\").replace('\\', "/")
    } else {
        texto
    }
}

impl Caminhos {
    /// Comando que os textos injetados mandam rodar. Leva o projeto explícito porque o Bash do
    /// Claude Code não recebe `CLAUDE_PROJECT_DIR`: sem isso, um `cd` ou um worktree leria e
    /// gravaria o estado em outra pasta.
    pub fn comando_execucao(&self) -> String {
        self.comando("execucao")
    }

    /// `<binário> <nome> --projeto <projeto>`.
    pub fn comando(&self, nome: &str) -> String {
        format!(
            "{} {nome} --projeto {}",
            crate::instalar::aspas_shell(&executavel()),
            crate::instalar::aspas_shell(&exibir(&self.projeto))
        )
    }

    /// Pasta como aparece nos textos: relativa à raiz do projeto quando está dentro dela.
    pub fn relativa(&self, pasta: &Path) -> String {
        exibir(pasta.strip_prefix(&self.raiz).unwrap_or(pasta))
    }

    /// Caminhos do projeto da sessão nascida em `pasta`, se for outro que não este: o verificador
    /// atende todas as sessões da máquina, e cada uma tem as próprias tarefas e execuções.
    /// `ROTEADOR_ESTADO` fixado por fora vale para todas.
    pub fn da_sessao(&self, pasta: &Path) -> Option<Caminhos> {
        if var("ROTEADOR_ESTADO").is_some() {
            return None;
        }
        let projeto = projeto_de(pasta, &self.claude_usuario)?;
        let mut outro = montar(projeto, &|_| None);
        if outro.projeto == self.projeto {
            return None;
        }
        outro.continuidade = self.continuidade.clone();
        outro.claude_usuario = self.claude_usuario.clone();
        Some(outro)
    }

    /// Caminhos resolvidos, para o ambiente do `notificar_cmd`. As sessões retomadas não os
    /// recebem: os ganchos delas resolvem o próprio projeto.
    pub fn ambiente_filho(&self) -> Vec<(String, String)> {
        let mut vars = vec![
            ("ROTEADOR_HOME", &self.home),
            ("ROTEADOR_ESTADO", &self.estado),
            ("ROTEADOR_RAIZ", &self.raiz),
            ("ROTEADOR_RAIZ_REPOSITORIO", &self.raiz_repositorio),
        ]
        .into_iter()
        .filter(|(nome, _)| env::var(nome).map(|v| v.trim().is_empty()).unwrap_or(true))
        .map(|(nome, p)| (nome.to_string(), p.to_string_lossy().into_owned()))
        .collect::<Vec<_>>();
        if env::var("ROTEADOR_CONFIG")
            .map(|v| v.trim().is_empty())
            .unwrap_or(true)
        {
            if let Some(cfg) = &self.config {
                vars.push(("ROTEADOR_CONFIG".into(), cfg.to_string_lossy().into_owned()));
            }
        }
        vars
    }
}

/// Pasta do plugin: o binário fica em `<raiz>/bin/`.
///
/// No Linux o `current_exe` segue links; se `bin/roteador` for um link para outro
/// lugar (ex.: `rust/target/release`), a raiz certa vem do caminho de invocação.
/// Vale a primeira candidata que tem `.claude-plugin/plugin.json`; sem nenhuma, a do executável.
pub fn raiz_plugin() -> Option<PathBuf> {
    // Declarada pelo Claude Code (`CLAUDE_PLUGIN_ROOT`) ou pelo usuário (`ROTEADOR_PLUGIN`).
    // Vale só se tiver o marcador do plugin; senão cai na descoberta pelo caminho do binário.
    let declarada = ["CLAUDE_PLUGIN_ROOT", "ROTEADOR_PLUGIN"]
        .iter()
        .filter_map(|v| var(v))
        .find(|r| r.join(".claude-plugin").join("plugin.json").is_file());
    if declarada.is_some() {
        return declarada;
    }
    let do_exe = env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.parent()?.to_path_buf()));
    let da_invocacao = env::args_os().next().map(PathBuf::from).and_then(|a| {
        // Só caminho com pasta (`roteador` puro foi achado pelo PATH: já é o `do_exe`).
        if a.components().count() < 2 {
            return None;
        }
        let a = if a.is_absolute() {
            a
        } else {
            env::current_dir().ok()?.join(a)
        };
        Some(a.parent()?.parent()?.to_path_buf())
    });
    let eh_plugin = |r: &PathBuf| r.join(".claude-plugin").join("plugin.json").is_file();
    match (do_exe, da_invocacao) {
        (Some(e), _) if eh_plugin(&e) => Some(e),
        (_, Some(i)) if eh_plugin(&i) => Some(i),
        (e, i) => e.or(i),
    }
}

pub fn resolver() -> Caminhos {
    resolver_em(None)
}

fn pasta_do_usuario() -> PathBuf {
    var("CLAUDE_CONFIG_DIR").unwrap_or_else(|| {
        var("HOME")
            .or_else(|| var("USERPROFILE"))
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".claude")
    })
}

/// Projeto a que `pasta` pertence: a mais próxima, dela para cima, com `.claude/roteador`. A do
/// usuário não conta: `~/.claude/roteador` guarda o `.env` da máquina, não um projeto.
fn projeto_de(pasta: &Path, usuario: &Path) -> Option<PathBuf> {
    pasta
        .ancestors()
        .find(|p| {
            let claude = p.join(".claude");
            claude.join("roteador").is_dir() && real(&claude) != real(usuario)
        })
        .map(Path::to_path_buf)
}

/// Como `resolver`, com o projeto dado por quem chama (`execucao --projeto`). Sem ele e sem
/// `CLAUDE_PROJECT_DIR` (o Bash do Claude Code não a recebe), procura da pasta atual para cima.
pub fn resolver_em(projeto: Option<PathBuf>) -> Caminhos {
    let projeto = projeto
        .or_else(|| var("CLAUDE_PROJECT_DIR"))
        .or_else(|| {
            let atual = env::current_dir().ok()?;
            Some(projeto_de(&atual, &pasta_do_usuario()).unwrap_or(atual))
        })
        .unwrap_or_else(|| PathBuf::from("."));
    montar(projeto, &var)
}

/// Caminhos de `projeto`; cada variável vale por si, e o estado padrão é sempre
/// `<projeto>/.claude/roteador`, mesmo com `ROTEADOR_HOME`.
fn montar(projeto: PathBuf, var: &dyn Fn(&str) -> Option<PathBuf>) -> Caminhos {
    let projeto = real(&projeto);
    let home = var("ROTEADOR_HOME").unwrap_or_else(|| projeto.join(".claude"));
    let estado = var("ROTEADOR_ESTADO").unwrap_or_else(|| projeto.join(".claude").join("roteador"));
    let config = var("ROTEADOR_CONFIG").or_else(|| {
        [
            estado.join("config.json"),
            home.join("roteador.config.json"),
            home.join("config").join("roteador.config.json"),
        ]
        .into_iter()
        .find(|c| c.exists())
        .or_else(|| {
            raiz_plugin()
                .map(|r| r.join("modelos").join("config.json"))
                .filter(|c| c.exists())
        })
    });
    let tarefas = var("ROTEADOR_TAREFAS_DIR").unwrap_or_else(|| estado.join("tarefas"));
    let usuario = pasta_do_usuario();
    let continuidade =
        var("ROTEADOR_CONTINUIDADE_DIR").unwrap_or_else(|| usuario.join("roteador-continuidade"));
    let raiz = var("ROTEADOR_RAIZ").unwrap_or_else(|| projeto.clone());
    let catalogo = var("ROTEADOR_CATALOGO").unwrap_or_else(|| raiz.join(".context"));
    let raiz_repositorio = var("ROTEADOR_RAIZ_REPOSITORIO")
        .unwrap_or_else(|| raiz_git(&projeto).unwrap_or_else(|| projeto.clone()));
    let execucao = var("ROTEADOR_EXECUCAO_DIR").unwrap_or_else(|| estado.join("execucao"));
    Caminhos {
        projeto,
        home,
        estado,
        config,
        tarefas,
        continuidade,
        raiz,
        catalogo,
        raiz_repositorio,
        execucao,
        claude_usuario: usuario,
    }
}

/// `ROTEADOR_MACHINE`, senão "VPS" se o nome da máquina tiver "vps", senão "LOCAL".
pub fn maquina() -> String {
    if let Ok(m) = env::var("ROTEADOR_MACHINE") {
        if !m.is_empty() {
            return m;
        }
    }
    let nome = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .or_else(|| env::var("COMPUTERNAME").ok())
        .or_else(|| env::var("HOSTNAME").ok())
        .unwrap_or_default();
    if nome.to_lowercase().contains("vps") {
        "VPS".into()
    } else {
        "LOCAL".into()
    }
}

/// Rótulo de largura fixa da linha de status (`[VPS]   `).
pub fn rotulo_maquina() -> String {
    format!("{:<8}", format!("[{}]", maquina().to_uppercase()))
}
