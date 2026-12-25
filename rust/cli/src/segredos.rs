//! Chaves do classificador num arquivo `.env`, sempre fora do git.
//!
//! Ordem de busca: variável de ambiente; `<projeto>/.claude/roteador/.env`;
//! `~/.claude/roteador/.env` (vale para todos os projetos da máquina). `ROTEADOR_ENV` aponta um
//! arquivo só, no lugar dos dois. O valor nunca é impresso nem entra na configuração em memória,
//! que só leva os caminhos.

use crate::caminhos::Caminhos;
use roteador_nucleo::json::campo;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const CHAVE_PADRAO: &str = "TYPESAFE_API_KEY";
/// Chave digitada na instalação do plugin (cofre do Claude Code), passada aos ganchos.
const VAR_PLUGIN: &str = "CLAUDE_PLUGIN_OPTION_CHAVE_CLASSIFICADOR";

/// Arquivos `.env` consultados, do mais específico para o mais geral.
pub fn arquivos(c: &Caminhos) -> Vec<PathBuf> {
    if let Some(unico) = crate::caminhos::var("ROTEADOR_ENV") {
        return vec![unico];
    }
    let mut lista = vec![
        c.estado.join(".env"),
        c.claude_usuario.join("roteador").join(".env"),
    ];
    lista.dedup();
    lista
}

/// Valor de `nome` num texto `.env`: `NOME=valor`, com `export`, aspas e comentário opcionais.
/// Vale a última ocorrência, como no shell.
fn valor_no_texto(texto: &str, nome: &str) -> Option<String> {
    texto
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|linha| {
            let linha = linha.trim();
            let linha = linha.strip_prefix("export ").unwrap_or(linha);
            let (chave, valor) = linha.split_once('=')?;
            (chave.trim() == nome).then(|| limpar(valor.trim()))
        })
        .next_back()
        .filter(|v| !v.is_empty())
}

fn limpar(valor: &str) -> String {
    for aspas in ['"', '\''] {
        if let Some(resto) = valor.strip_prefix(aspas) {
            if let Some(fim) = resto.find(aspas) {
                return resto[..fim].trim().to_string();
            }
        }
    }
    // Sem aspas, ` #` abre comentário; `#` colado faz parte do valor.
    if valor.starts_with('#') {
        return String::new();
    }
    valor.split(" #").next().unwrap_or("").trim().to_string()
}

fn do_ambiente(nome: &str) -> Option<String> {
    std::env::var(nome)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Valor de `nome` e de onde veio (texto para o usuário).
fn achar(nome: &str, arquivos: &[PathBuf]) -> Option<(String, String)> {
    if let Some(v) = do_ambiente(nome) {
        return Some((v, "variável de ambiente".into()));
    }
    arquivos.iter().find_map(|arquivo| {
        let bytes = std::fs::read(arquivo).ok()?;
        let valor = valor_no_texto(&String::from_utf8_lossy(&bytes), nome)?;
        Some((valor, arquivo.display().to_string()))
    })
}

/// Variável (ambiente ou `.env`), sem a origem.
pub fn valor(nome: &str, arquivos: &[PathBuf]) -> Option<String> {
    achar(nome, arquivos).map(|(v, _)| v)
}

/// Chave do classificador: `nome` no ambiente ou no `.env`; por último, a do cofre do plugin.
pub fn chave(nome: &str, arquivos: &[PathBuf]) -> Option<(String, String)> {
    achar(nome, arquivos)
        .or_else(|| do_ambiente(VAR_PLUGIN).map(|v| (v, "configuração do plugin".into())))
}

/// Nome da variável da chave na configuração.
pub fn nome_da_chave(config: &Value) -> &str {
    campo(campo(config, "classificador"), "chave_env")
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(CHAVE_PADRAO)
}

/// Mensagem de chave faltando, ou `None` se ela existe ou se este classificador não a usa.
pub fn falta(c: &Caminhos, config: &Value) -> Option<String> {
    if campo(campo(config, "classificador"), "tipo").as_str() == Some("regras")
        || std::env::var("ROTEADOR_CLASSIFICADOR").as_deref() == Ok("gravado")
    {
        return None;
    }
    let nome = nome_da_chave(config);
    let lista = arquivos(c);
    if chave(nome, &lista).is_some() {
        return None;
    }
    let onde = lista
        .iter()
        .map(|a| a.display().to_string())
        .collect::<Vec<_>>()
        .join(" ou ");
    Some(format!(
        "falta a chave do classificador: ponha `{nome}=...` em {onde}"
    ))
}

/// Problemas de guarda dos `.env` existentes: no git ou legíveis por outros usuários.
pub fn mal_guardados(c: &Caminhos) -> Vec<String> {
    arquivos(c)
        .iter()
        .filter(|a| a.is_file())
        .flat_map(|a| {
            let mut achados = Vec::new();
            if no_git(a) {
                achados.push(format!(
                    "{} está no git: tire com `git rm --cached` e troque a chave",
                    a.display()
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if a.metadata()
                    .is_ok_and(|m| m.permissions().mode() & 0o077 != 0)
                {
                    achados.push(format!(
                        "{} pode ser lido por outros usuários: rode `chmod 600`",
                        a.display()
                    ));
                }
            }
            achados
        })
        .collect()
}

fn no_git(arquivo: &Path) -> bool {
    let (Some(pasta), Some(nome)) = (arquivo.parent(), arquivo.file_name()) else {
        return false;
    };
    Command::new("git")
        .args(["ls-files", "--error-unmatch", "--"])
        .arg(nome)
        .current_dir(pasta)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn formatos_do_env() {
        let texto = "\u{feff}# comentário\r\nA=1\r\nexport B = \"dois # não é comentário\" # é\n\
                     C='três'\nD=qua#tro # fim\nVAZIA=\nCOM=# só comentário\nA=ultima\nSEM_IGUAL\n";
        let v = |n| valor_no_texto(texto, n);
        assert_eq!(v("A").as_deref(), Some("ultima"));
        assert_eq!(v("B").as_deref(), Some("dois # não é comentário"));
        assert_eq!(v("C").as_deref(), Some("três"));
        assert_eq!(v("D").as_deref(), Some("qua#tro"));
        for ausente in ["VAZIA", "COM", "SEM_IGUAL", "OUTRA"] {
            assert_eq!(v(ausente), None, "{ausente}");
        }
    }
}
