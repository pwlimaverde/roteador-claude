//! Caminhos do projeto: os mesmos de `hooks/caminhos.py` + `python/entrada.py`
//! (variável de ambiente primeiro; sem ela, o layout do plugin a partir de
//! `CLAUDE_PROJECT_DIR` ou da pasta atual).

use std::env;
use std::path::{Path, PathBuf};

fn var(nome: &str) -> Option<PathBuf> {
    env::var_os(nome)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

pub struct Caminhos {
    pub estado: PathBuf,
    pub config: Option<PathBuf>,
    pub tarefas: PathBuf,
    pub continuidade: PathBuf,
}

/// Pasta do plugin: o binário fica em `<raiz>/bin/`.
fn raiz_plugin() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    exe.parent()?.parent().map(Path::to_path_buf)
}

pub fn resolver() -> Caminhos {
    let projeto = var("CLAUDE_PROJECT_DIR")
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let home = var("ROTEADOR_HOME").unwrap_or_else(|| projeto.join(".claude"));
    let estado = var("ROTEADOR_ESTADO").unwrap_or_else(|| home.join("roteador"));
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
    let usuario = var("CLAUDE_CONFIG_DIR").unwrap_or_else(|| {
        var("HOME")
            .or_else(|| var("USERPROFILE"))
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".claude")
    });
    let continuidade =
        var("ROTEADOR_CONTINUIDADE_DIR").unwrap_or_else(|| usuario.join("roteador-continuidade"));
    Caminhos {
        estado,
        config,
        tarefas,
        continuidade,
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
