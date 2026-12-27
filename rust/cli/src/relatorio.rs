//! `roteador relatorio salvar|listar|buscar|mostrar`: um relatório curto por tarefa, em
//! `<pasta>/AAAA/MM/T-…-<slug>.md`, e o `INDICE.md` da pasta.

use crate::armazem::{gravar_texto, travar};
use crate::caminhos::{exibir, real, Caminhos};
use crate::execucao;
use crate::relogio::agora;
use crate::tarefas;
use roteador_nucleo::config::pasta_dos_relatorios;
use roteador_nucleo::json::campo;
use roteador_nucleo::relatorio::{self as nucleo, Relatorio};
use roteador_nucleo::tarefas::valido;
use roteador_nucleo::tempo::{escrever_iso, ler_iso};
use serde_json::{json, Value};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

const COMMITS_MAX: &str = "20";
const RESULTADOS_MAX: usize = 10;

fn erro(texto: &str) -> i32 {
    eprintln!("erro: {texto}");
    1
}

/// Pasta dos relatórios finais: a da configuração, dentro do projeto, ou a do estado.
pub fn pasta(c: &Caminhos, config: &Value) -> Result<PathBuf, String> {
    Ok(match pasta_dos_relatorios(config)? {
        Some(p) => c.projeto.join(p),
        None => c.estado.join("relatorios"),
    })
}

/// Subpastas com nome só de algarismos (`2026`, `12`), sem seguir links. `brutos/` fica fora.
fn subpastas(pasta: &Path, digitos: usize) -> Vec<PathBuf> {
    entradas(pasta, |nome, tipo| {
        tipo.is_dir() && nome.len() == digitos && nome.bytes().all(|b| b.is_ascii_digit())
    })
}

fn entradas(pasta: &Path, vale: impl Fn(&str, fs::FileType) -> bool) -> Vec<PathBuf> {
    fs::read_dir(pasta)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.file_type()
                .is_ok_and(|t| e.file_name().to_str().is_some_and(|n| vale(n, t)))
        })
        .map(|e| e.path())
        .collect()
}

fn arquivos(pasta: &Path) -> Vec<PathBuf> {
    subpastas(pasta, 4)
        .iter()
        .flat_map(|ano| subpastas(ano, 2))
        .flat_map(|mes| {
            entradas(&mes, |nome, tipo| {
                tipo.is_file() && nome.starts_with("T-") && nome.ends_with(".md")
            })
        })
        .collect()
}

/// Relatórios lidos, com o caminho relativo à pasta (sempre com `/`).
fn todos(pasta: &Path) -> Vec<(Relatorio, String)> {
    arquivos(pasta)
        .into_iter()
        .filter_map(|arq| {
            let r = nucleo::ler(&fs::read_to_string(&arq).ok()?)?;
            let relativo = arq.strip_prefix(pasta).ok()?.to_string_lossy();
            Some((r, relativo.replace('\\', "/")))
        })
        .collect()
}

/// O arquivo desta tarefa, seja qual for o título gravado.
fn da_tarefa(pasta: &Path, id: &str) -> Option<(PathBuf, Relatorio)> {
    arquivos(pasta)
        .into_iter()
        .filter(|a| {
            a.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(id))
        })
        .find_map(|a| {
            let r = nucleo::ler(&fs::read_to_string(&a).ok()?)?;
            (r.tarefa == id).then_some((a, r))
        })
}

/// Pasta em que ler o git: a atual, se for do mesmo repositório do projeto (um worktree, por
/// exemplo), senão o projeto.
fn pasta_do_git(c: &Caminhos) -> PathBuf {
    let comum = |p: &Path| {
        let dir = execucao::git(p, &["rev-parse", "--git-common-dir"], 5)?;
        Some(real(&p.join(dir)))
    };
    std::env::current_dir()
        .ok()
        .filter(|atual| comum(atual).is_some_and(|a| comum(&c.projeto) == Some(a)))
        .unwrap_or_else(|| c.projeto.clone())
}

/// Branch atual e os commits dela feitos desde `inicio`; vazios fora de um repositório.
fn do_git(c: &Caminhos, inicio: &str) -> (String, Vec<String>) {
    let pasta = pasta_do_git(c);
    let branch = execucao::git(&pasta, &["branch", "--show-current"], 5).unwrap_or_default();
    let desde = format!("--since={inicio}");
    let args = ["log", "--format=%h", "-n", COMMITS_MAX, &desde, "HEAD"];
    let commits = execucao::git(&pasta, &args, 5)
        .map(|t| t.lines().map(str::to_string).collect())
        .unwrap_or_default();
    (branch, commits)
}

fn iso_z(texto: &str) -> String {
    texto.replace("+00:00", "Z")
}

pub struct Salvar<'a> {
    pub tarefa: &'a str,
    pub tipo: &'a str,
    pub situacao: &'a str,
    pub titulo: Option<&'a str>,
}

pub fn salvar(c: &Caminhos, config: &Value, s: &Salvar<'_>, entrada: &str) -> i32 {
    let Some(tarefa) = tarefas::ler(&c.tarefas, s.tarefa) else {
        return erro(&format!("tarefa {} não existe", s.tarefa));
    };
    let (titulo, corpo) = match nucleo::validar(entrada, s.tipo) {
        Ok(v) => v,
        Err(e) => return erro(&format!("relatório recusado: {e}")),
    };
    let pasta = match pasta(c, config) {
        Ok(p) => p,
        Err(e) => return erro(&e),
    };
    let titulo = s
        .titulo
        .map(str::to_string)
        .or(titulo)
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| campo(&tarefa, "titulo").as_str().unwrap_or("").to_string());
    let gravado = gravar(c, &pasta, &tarefa, s, nucleo::titulo_limpo(&titulo), corpo);
    let (arq, corpo) = match gravado {
        Ok(v) => v,
        Err(e) => {
            return erro(&format!(
                "não foi possível gravar em {}: {}",
                exibir(&pasta),
                crate::armazem::nome_do_erro(&e)
            ))
        }
    };
    let caminho = c.relativa(&arq);
    if nucleo::longo_demais(&corpo) {
        eprintln!(
            "aviso: relatório com mais de {} caracteres; o alvo é 1.500",
            nucleo::LIMITE_AVISO
        );
    }
    if let Err(e) = marcar_tarefa(c, &tarefa, s, &caminho) {
        println!("{caminho}");
        return erro(&format!("relatório gravado, mas a tarefa não mudou: {e}"));
    }
    println!("{caminho}");
    0
}

fn gravar(
    c: &Caminhos,
    pasta: &Path,
    tarefa: &Value,
    s: &Salvar<'_>,
    titulo: String,
    corpo: String,
) -> io::Result<(PathBuf, String)> {
    let _trava = travar(&c.estado.join("relatorios.lock"), Duration::from_secs(5))?;
    let fim = iso_z(&escrever_iso(agora()));
    let anterior = da_tarefa(pasta, s.tarefa);
    let inicio = anterior
        .as_ref()
        .map(|(_, r)| r.inicio.clone())
        .filter(|i| !i.is_empty())
        .or_else(|| campo(tarefa, "criada_em").as_str().map(iso_z))
        .unwrap_or_else(|| fim.clone());
    let (branch, commits) = do_git(c, &inicio);
    let arq = match anterior {
        Some((arq, _)) => arq,
        None => pasta.join(&fim[..4]).join(&fim[5..7]).join(format!(
            "{}-{}.md",
            s.tarefa,
            nucleo::slug(&titulo)
        )),
    };
    let r = Relatorio {
        tarefa: s.tarefa.into(),
        titulo,
        tipo: s.tipo.into(),
        situacao: s.situacao.into(),
        inicio,
        fim,
        branch,
        commits,
        corpo,
    };
    gravar_texto(&arq, &nucleo::escrever(&r))?;
    gravar_texto(&pasta.join("INDICE.md"), &nucleo::indice(&todos(pasta)))?;
    Ok((arq, r.corpo))
}

/// Ponto da tarefa: o relatório `parcial` dela, gravado a partir de `desde`.
pub fn ponto_salvo(c: &Caminhos, tarefa: &str, desde: i64) -> Option<Relatorio> {
    let config = crate::roteador::carregar_config(c).ok()?;
    let (_, r) = da_tarefa(&pasta(c, &config).ok()?, tarefa)?;
    (r.situacao == "parcial" && ler_iso(&r.fim)? >= desde).then_some(r)
}

/// `concluida` fecha a tarefa; `parcial` e `bloqueada` a mantêm (ou a põem de volta) aberta.
fn marcar_tarefa(c: &Caminhos, tarefa: &Value, s: &Salvar<'_>, caminho: &str) -> io::Result<()> {
    let estado = campo(tarefa, "estado").as_str().unwrap_or("");
    let destino = if s.situacao == "concluida" {
        Some("concluida")
    } else {
        tarefas::FINAIS.contains(&estado).then_some("em_andamento")
    };
    if let Some(d) = destino {
        tarefas::transicionar(&c.tarefas, s.tarefa, d, Some("relatorio_salvo"))?;
    }
    tarefas::atualizar(&c.tarefas, s.tarefa, |t| {
        t.insert("relatorio".into(), json!(caminho));
        Ok(())
    })?;
    Ok(())
}

/// Os relatórios da pasta, do mais recente para o mais antigo.
fn carregar(c: &Caminhos, config: &Value) -> Result<(PathBuf, Vec<(Relatorio, String)>), String> {
    let pasta = pasta(c, config)?;
    let mut itens = todos(&pasta);
    itens.sort_by(|a, b| (&b.0.fim, &b.0.tarefa).cmp(&(&a.0.fim, &a.0.tarefa)));
    Ok((pasta, itens))
}

fn linha(r: &Relatorio) -> String {
    format!(
        "{} · {} · {} · {} · {}",
        nucleo::dia(r),
        r.tarefa,
        r.tipo,
        r.situacao,
        r.titulo
    )
}

pub fn listar(c: &Caminhos, config: &Value, dias: Option<u32>, tipo: Option<&str>) -> i32 {
    let itens = match carregar(c, config) {
        Ok((_, i)) => i,
        Err(e) => return erro(&e),
    };
    let corte = dias.map(|d| agora() - i64::from(d) * 86_400);
    let linhas: Vec<String> = itens
        .iter()
        .filter(|(r, _)| tipo.is_none_or(|t| r.tipo == t))
        .filter(|(r, _)| corte.is_none_or(|c| ler_iso(&r.fim).is_some_and(|f| f >= c)))
        .map(|(r, _)| linha(r))
        .collect();
    if linhas.is_empty() {
        println!("nenhum relatório");
    } else {
        println!("{}", linhas.join("\n"));
    }
    0
}

pub fn buscar(c: &Caminhos, config: &Value, palavras: &[String]) -> i32 {
    let (pasta, itens) = match carregar(c, config) {
        Ok(v) => v,
        Err(e) => return erro(&e),
    };
    let achados = nucleo::buscar(&itens, palavras, RESULTADOS_MAX);
    if achados.is_empty() {
        println!("nenhum relatório com essas palavras");
    }
    for (i, trecho) in achados {
        let (r, caminho) = &itens[i];
        println!(
            "{}\n  {trecho}\n  {}",
            linha(r),
            c.relativa(&pasta.join(caminho))
        );
    }
    0
}

pub fn mostrar(c: &Caminhos, config: &Value, id: &str) -> i32 {
    if !valido(id) {
        return erro(&format!("id de tarefa inválido: '{id}'"));
    }
    let pasta = match pasta(c, config) {
        Ok(p) => p,
        Err(e) => return erro(&e),
    };
    match da_tarefa(&pasta, id).and_then(|(arq, _)| fs::read_to_string(arq).ok()) {
        Some(texto) => {
            print!("{texto}");
            0
        }
        None => erro(&format!("a tarefa {id} não tem relatório")),
    }
}
