//! `roteador-ferramentas`: comandos de desenvolvimento do roteador.
//!
//! corpus conferir [--motor <bin>] [--so politica|gancho] [--casos <nomes>...]
//! corpus gravar   [--motor <bin>]        regrava `esperado` (revise o diff)
//! medir <bin> [--vezes N]                p50 e p95 de `politica`, `status-linha` e `hook`
//! troca --status | --reverter [PASTA] [--forcar] [--sem-timer] [--sem-recarregar] ...

use clap::{Parser, Subcommand};
#[cfg(unix)]
use roteador_ferramentas::troca;
use roteador_ferramentas::{corpus, medir};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "roteador-ferramentas",
    about = "Ferramentas de desenvolvimento do roteador"
)]
struct Cli {
    #[command(subcommand)]
    comando: Comando,
}

#[derive(Subcommand)]
enum Comando {
    /// Corpus de contrato: conferir o binário contra o `esperado` ou regravá-lo.
    Corpus {
        #[command(subcommand)]
        acao: AcaoCorpus,
    },
    /// Mede a partida do binário (p50 e p95).
    Medir {
        binario: PathBuf,
        #[arg(long, default_value_t = 40)]
        vezes: usize,
    },
    /// Reversão da troca dos ganchos do VPS (`--status` e `--reverter`).
    #[cfg(unix)]
    Troca {
        #[arg(long)]
        status: bool,
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        reverter: Option<String>,
        #[arg(long)]
        forcar: bool,
        #[arg(long)]
        sem_timer: bool,
        #[arg(long)]
        sem_recarregar: bool,
        #[arg(long)]
        backups: Option<PathBuf>,
        #[arg(long)]
        projeto: Option<PathBuf>,
        #[arg(long)]
        unit: Option<PathBuf>,
        #[arg(long)]
        plugin: Option<PathBuf>,
        #[arg(long = "settings-global")]
        settings_global: Option<PathBuf>,
        #[arg(long = "claude-json")]
        claude_json: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum AcaoCorpus {
    Conferir {
        #[arg(long)]
        motor: Option<PathBuf>,
        #[arg(long)]
        so: Option<String>,
        #[arg(long, num_args = 1..)]
        casos: Vec<String>,
    },
    Gravar {
        #[arg(long)]
        motor: Option<PathBuf>,
    },
}

/// Binário padrão: o de release do repositório.
fn motor_padrao(motor: Option<PathBuf>) -> PathBuf {
    motor.unwrap_or_else(|| corpus::raiz().join("rust/target/release/roteador"))
}

fn executar_corpus(acao: AcaoCorpus) -> Result<i32, String> {
    match acao {
        AcaoCorpus::Gravar { motor } => {
            let total = corpus::gravar(&motor_padrao(motor))?;
            println!("{total} casos gravados em corpus/casos.json");
            Ok(0)
        }
        AcaoCorpus::Conferir { motor, so, casos } => {
            let motor = motor_padrao(motor);
            let total = corpus::contar(so.as_deref(), &casos)?;
            let diferencas = corpus::conferir(&motor, so.as_deref(), &casos)?;
            for d in &diferencas {
                println!(
                    "DIFERENTE {}\n  esperado: {}\n  obtido:   {}",
                    d.nome, d.esperado, d.obtido
                );
            }
            println!("{} / {total} casos iguais", total - diferencas.len());
            Ok(if diferencas.is_empty() { 0 } else { 1 })
        }
    }
}

fn executar(cli: Cli) -> Result<i32, String> {
    match cli.comando {
        Comando::Corpus { acao } => executar_corpus(acao),
        Comando::Medir { binario, vezes } => {
            medir::comando(Path::new(&binario), vezes)?;
            Ok(0)
        }
        #[cfg(unix)]
        Comando::Troca {
            status,
            reverter,
            forcar,
            sem_timer,
            sem_recarregar,
            backups,
            projeto,
            unit,
            plugin,
            settings_global,
            claude_json,
        } => {
            let raiz = corpus::raiz();
            let opcoes = troca::Opcoes {
                reverter,
                status,
                forcar,
                sem_timer,
                sem_recarregar,
                backups,
                projeto: projeto.unwrap_or_else(|| {
                    PathBuf::from("/opt/smartcore/ops/smart-core-assistant-v2/smart-agent-config")
                }),
                plugin: plugin.unwrap_or(raiz),
                unit: unit.unwrap_or_else(|| {
                    PathBuf::from("/etc/systemd/system/roteador-continuidade.service")
                }),
                settings_global,
                claude_json,
            };
            Ok(troca::comando(&opcoes))
        }
    }
}

fn main() -> ExitCode {
    match executar(Cli::parse()) {
        Ok(codigo) => ExitCode::from(u8::try_from(codigo.clamp(0, 255)).unwrap_or(1)),
        Err(erro) => {
            eprintln!("erro: {erro}");
            ExitCode::from(1)
        }
    }
}
