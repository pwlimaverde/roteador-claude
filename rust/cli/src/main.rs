//! CLI do roteador (plano 49, fase 5).
//!
//! Portados para Rust, com paridade conferida no corpus: `politica`, `tarefa`,
//! `modo`, `status-linha`, `mascarar` e `versao`. Os demais (`hook`, `execucao`,
//! `verificar`, `instalar`, `config`) ainda são delegados ao motor Python
//! (`python/entrada.py`) com os mesmos argumentos e o mesmo stdin, até o porte
//! completo do gancho (pendência registrada em `docs/checklist.md`).

mod armazem;
mod caminhos;
mod status;
mod tarefa;

use clap::{Parser, Subcommand};
use roteador_nucleo::{config, mascarar::mascarar, politica};
use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};

pub const VERSAO_MOTOR: &str = env!("CARGO_PKG_VERSION");

#[derive(Parser)]
#[command(
    name = "roteador",
    about = "Roteador de modelo e seletor de skill para o Claude Code"
)]
struct Cli {
    #[command(subcommand)]
    comando: Comando,
}

#[derive(Subcommand)]
enum Comando {
    /// Decisão pura a partir de um JSON no stdin (contrato da paridade).
    Politica,
    /// Tarefas: listar [--todas] | mostrar <id> | fechar <id> [--abandonar].
    Tarefa {
        #[command(subcommand)]
        acao: Option<AcaoTarefa>,
    },
    /// Modo do roteador (on | skills | off) ou o estado atual.
    Modo { acao: Option<String> },
    /// Linha de status do Claude Code (JSON da sessão no stdin).
    StatusLinha,
    /// Mascara segredos do texto do stdin.
    Mascarar,
    /// Versão do motor.
    Versao,
    /// Comandos ainda servidos pelo motor Python (hook, execucao, verificar, instalar, config).
    #[command(external_subcommand)]
    Delegado(Vec<String>),
}

#[derive(Subcommand)]
enum AcaoTarefa {
    Listar {
        #[arg(long)]
        todas: bool,
    },
    Mostrar {
        id: String,
    },
    Fechar {
        id: String,
        #[arg(long)]
        abandonar: bool,
    },
}

fn ler_stdin() -> String {
    let mut texto = String::new();
    let _ = std::io::stdin().read_to_string(&mut texto);
    texto
}

fn ler_stdin_json() -> Value {
    serde_json::from_str::<Value>(&ler_stdin())
        .ok()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn texto(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty())
}

fn comando_politica() -> i32 {
    let dados = ler_stdin_json();
    let bruto = dados.get("config").cloned().unwrap_or_else(|| json!({}));
    let cfg = match config::normalizar(&bruto) {
        Ok(c) => c,
        Err(erro) => {
            eprintln!("erro: {erro}");
            return 1;
        }
    };
    let skill_forcada = dados.get("skill_forcada").and_then(texto);
    let fase_skill = dados.get("fase_skill").and_then(texto);
    let decisao = match dados
        .get("falha")
        .filter(|f| roteador_nucleo::json::verdadeiro(f))
    {
        Some(falha) => {
            let motivo = falha
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| falha.to_string());
            politica::decisao_de_falha(&cfg, &motivo, skill_forcada, fase_skill)
        }
        None => {
            let respostas = dados
                .get("respostas")
                .filter(|r| r.is_object())
                .cloned()
                .unwrap_or_else(|| json!({}));
            let entrada = politica::Entrada {
                texto: dados.get("texto").and_then(Value::as_str).unwrap_or(""),
                anterior: dados.get("anterior").filter(|a| a.is_object()),
                nivel_forcado: dados.get("nivel_forcado").and_then(texto),
                skill_forcada,
                fase_skill,
            };
            politica::decidir(&cfg, &respostas, &entrada)
        }
    };
    // `sort_keys=True` do Python: ordena antes de imprimir.
    let mut pares: Vec<(String, Value)> = decisao.into_iter().collect();
    pares.sort_by(|a, b| a.0.cmp(&b.0));
    println!("{}", Value::Object(pares.into_iter().collect()));
    0
}

/// Configuração carregada (v1 ou v2) já na visão interna; vazia se não houver.
fn carregar_config(c: &caminhos::Caminhos) -> Value {
    c.config
        .as_ref()
        .and_then(|p| armazem::ler_json(p))
        .and_then(|v| config::normalizar(&v).ok())
        .unwrap_or_else(|| json!({}))
}

fn raiz_plugin() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()?
        .parent()
        .map(PathBuf::from)
}

/// Repassa o comando ao motor Python, com o mesmo stdin. Um gancho nunca derruba a sessão.
fn delegar(args: &[String]) -> i32 {
    let gancho = args.first().map(String::as_str) == Some("hook");
    let script = std::env::var_os("ROTEADOR_PYTHON_ENTRADA")
        .map(PathBuf::from)
        .or_else(|| raiz_plugin().map(|r| r.join("python").join("entrada.py")));
    let Some(script) = script.filter(|s| s.exists()) else {
        eprintln!(
            "roteador: motor Python não encontrado para `{}`",
            args.join(" ")
        );
        return if gancho { 0 } else { 2 };
    };
    let interpretador = std::env::var("ROTEADOR_PYTHON")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if cfg!(windows) {
                "py".into()
            } else {
                "python3".into()
            }
        });
    let estado = Command::new(interpretador)
        .arg("-I")
        .arg(script)
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status();
    match estado {
        Ok(s) => s.code().unwrap_or(if gancho { 0 } else { 1 }),
        Err(erro) => {
            eprintln!("roteador: falha ao chamar o motor Python: {erro}");
            if gancho {
                0
            } else {
                2
            }
        }
    }
}

fn executar(cli: Cli) -> i32 {
    match cli.comando {
        Comando::Politica => comando_politica(),
        Comando::Tarefa { acao } => {
            let c = caminhos::resolver();
            match acao.unwrap_or(AcaoTarefa::Listar { todas: false }) {
                AcaoTarefa::Listar { todas } => tarefa::listar(&c, todas),
                AcaoTarefa::Mostrar { id } => tarefa::mostrar(&c, &id),
                AcaoTarefa::Fechar { id, abandonar } => tarefa::fechar(&c, &id, abandonar),
            }
        }
        Comando::Modo { acao } => {
            let c = caminhos::resolver();
            let cfg = carregar_config(&c);
            let raiz = std::env::var_os("ROTEADOR_RAIZ")
                .or_else(|| std::env::var_os("CLAUDE_PROJECT_DIR"))
                .map(PathBuf::from)
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| PathBuf::from("."));
            let acao = acao.unwrap_or_else(|| "status".into());
            status::modo(&c, &cfg, &raiz, &acao)
        }
        Comando::StatusLinha => {
            let c = caminhos::resolver();
            println!("{}", status::status_linha(&c, &ler_stdin_json()));
            0
        }
        Comando::Mascarar => {
            print!("{}", mascarar(&ler_stdin()));
            0
        }
        Comando::Versao => {
            let plugin = std::env::var("ROTEADOR_VERSAO_PLUGIN")
                .ok()
                .filter(|v| !v.is_empty());
            println!(
                "motor {VERSAO_MOTOR} (rust) · plugin {}",
                plugin.as_deref().unwrap_or("?")
            );
            0
        }
        Comando::Delegado(args) => delegar(&args),
    }
}

fn main() -> ExitCode {
    let codigo = executar(Cli::parse());
    ExitCode::from(u8::try_from(codigo.clamp(0, 255)).unwrap_or(1))
}
