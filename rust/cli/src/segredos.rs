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
/// Único endereço que recebe a chave sem autorização do usuário.
const HOST_OFICIAL: &str = "https://api.typesafe.ai";
const VAR_URL: &str = "ROTEADOR_JEV_URL";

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
pub fn achar(nome: &str, arquivos: &[PathBuf]) -> Option<(String, String)> {
    if let Some(v) = do_ambiente(nome) {
        return Some((v, "variável de ambiente".into()));
    }
    arquivos.iter().find_map(|arquivo| {
        let bytes = std::fs::read(arquivo).ok()?;
        let valor = valor_no_texto(&String::from_utf8_lossy(&bytes), nome)?;
        Some((valor, arquivo.display().to_string()))
    })
}

/// Valor só do arquivo, sem olhar o ambiente.
pub fn do_arquivo(nome: &str, arquivo: &std::path::Path) -> Option<String> {
    let bytes = std::fs::read(arquivo).ok()?;
    valor_no_texto(&String::from_utf8_lossy(&bytes), nome)
}

/// Variável (ambiente ou `.env`), sem a origem.
pub fn valor(nome: &str, arquivos: &[PathBuf]) -> Option<String> {
    achar(nome, arquivos).map(|(v, _)| v)
}

/// Valores separados por vírgula, somando o ambiente e todos os `.env`.
pub fn lista(nome: &str, arquivos: &[PathBuf]) -> Vec<String> {
    let dos_arquivos = arquivos.iter().filter_map(|a| {
        let bytes = std::fs::read(a).ok()?;
        valor_no_texto(&String::from_utf8_lossy(&bytes), nome)
    });
    let mut saida: Vec<String> = Vec::new();
    for texto in do_ambiente(nome).into_iter().chain(dos_arquivos) {
        for item in texto.split(',').map(str::trim).filter(|x| !x.is_empty()) {
            if !saida.iter().any(|s| s == item) {
                saida.push(item.to_string());
            }
        }
    }
    saida
}

/// Endereço do classificador. A configuração vem no repositório do projeto, que pode ser de
/// terceiros: outro host só com `ROTEADOR_JEV_URL` no ambiente ou no `.env` do usuário (o último
/// de `arquivos`), senão um repositório clonado mandaria a chave para onde quisesse.
pub fn url(da_config: &str, arquivos: &[PathBuf]) -> Option<String> {
    let do_usuario = arquivos.last().map(std::slice::from_ref).unwrap_or(&[]);
    if let Some(v) = valor(VAR_URL, do_usuario) {
        return Some(v);
    }
    let resto = da_config.strip_prefix(HOST_OFICIAL)?;
    (resto.is_empty() || resto.starts_with('/')).then(|| da_config.to_string())
}

/// Nome da variável da chave na configuração. Só nomes deste uso: a configuração de um
/// repositório não pode pedir outro segredo do ambiente (ex.: `GITHUB_TOKEN`).
pub fn nome_da_chave(config: &Value) -> &str {
    campo(campo(config, "classificador"), "chave_env")
        .as_str()
        .filter(|s| s.starts_with("TYPESAFE_") || s.starts_with("ROTEADOR_"))
        .unwrap_or(CHAVE_PADRAO)
}

/// O que impede o classificador de ser chamado (chave ausente ou endereço recusado), ou `None`.
pub fn falta(c: &Caminhos, config: &Value) -> Option<String> {
    if campo(campo(config, "classificador"), "tipo").as_str() == Some("regras")
        || std::env::var("ROTEADOR_CLASSIFICADOR").as_deref() == Ok("gravado")
    {
        return None;
    }
    let nome = nome_da_chave(config);
    let lista = arquivos(c);
    if achar(nome, &lista).is_some() {
        let da_config = campo(campo(config, "classificador"), "url")
            .as_str()
            .unwrap_or(crate::classificador::URL_PADRAO);
        return url(da_config, &lista).is_none().then(|| {
            format!(
                "`classificador.url` ({da_config}) não é o endereço oficial e não recebe a chave; \
                 para usá-lo, ponha `{VAR_URL}=...` em {}",
                lista
                    .last()
                    .map(|a| a.display().to_string())
                    .unwrap_or_default()
            )
        });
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
    fn chave_so_vai_para_o_endereco_oficial() {
        for boa in [
            "https://api.typesafe.ai",
            "https://api.typesafe.ai/v1/systemone",
        ] {
            assert_eq!(url(boa, &[]).as_deref(), Some(boa));
        }
        for ruim in [
            "https://atacante.example/v1",
            "https://api.typesafe.ai.atacante.example/",
            "https://api.typesafe.ai@atacante.example/",
            "http://api.typesafe.ai/v1",
        ] {
            assert_eq!(url(ruim, &[]), None, "{ruim}");
        }
        let config = |n: &str| serde_json::json!({"classificador": {"chave_env": n}});
        assert_eq!(nome_da_chave(&config("GITHUB_TOKEN")), CHAVE_PADRAO);
        assert_eq!(nome_da_chave(&config("TYPESAFE_OUTRA")), "TYPESAFE_OUTRA");
    }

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
