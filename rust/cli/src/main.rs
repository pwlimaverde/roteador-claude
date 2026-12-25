//! CLI do roteador (plano 49, fase 5).
//!
//! Todos os comandos em Rust, sem o motor Python: `hook` (todos os eventos: roteador +
//! continuidade), `verificar` (agendador da continuidade), `instalar` (projeto e
//! agendador), `politica`, `tarefa`, `modo`, `status-linha`, `mascarar`, `execucao`,
//! `config migrar` e `versao` (ver `docs/plano-porte-hook-rust.md`, passo H7).

mod armazem;
mod biblioteca;
mod caminhos;
mod catalogo;
mod classificador;
mod continuidade;
mod execucao;
mod instalar;
mod relogio;
mod roteador;
mod status;
mod tarefa;
mod tarefas;
mod verificador;

use clap::{Parser, Subcommand};
use roteador_nucleo::{config, mascarar::mascarar, politica};
use serde_json::{json, Value};
use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::OnceLock;
use std::time::Instant;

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
    /// Gancho do Claude Code (JSON do evento no stdin): roteador e continuidade.
    Hook {
        /// Ignorados (o Python também os ignora); um erro de argumento sairia com 2 e bloquearia.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, hide = true)]
        _resto: Vec<String>,
    },
    /// Estado da execução ponta a ponta.
    Execucao {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// `config migrar`: grava a configuração v2 no lugar da v1 (backup `.v1.bak`).
    Config {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Verificador da continuidade: `verificar [--seco] [--sessao <sid>]`.
    Verificar {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Confere a biblioteca de skills e a configuração (`validar [--teto-payload N]`).
    Validar {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Gera os comandos de uso manual a partir da biblioteca (`stubs [--check]`).
    Stubs {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Prepara um projeto e, se pedido, o agendador (systemd, cron ou schtasks).
    #[command(disable_help_flag = true)]
    Instalar {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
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
        Some(falha) => politica::decisao_de_falha(&cfg, falha, skill_forcada, fase_skill),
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

/// Comandos de configuração (`validar`, `stubs`) não podem seguir com uma configuração ruim:
/// reportam o motivo e saem com 1, em vez de conferir um conjunto vazio e dar "ok".
fn configuracao_invalida(erro: roteador::Interno) -> i32 {
    println!("ERRO: configuração inválida ({})", erro.0);
    1
}

/// Configuração carregada (v1 ou v2) já na visão interna; vazia se não houver.
fn carregar_config(c: &caminhos::Caminhos) -> Value {
    c.config
        .as_ref()
        .and_then(|p| armazem::ler_json(p))
        .and_then(|v| config::normalizar(&v).ok())
        .unwrap_or_else(|| json!({}))
}

/// Eventos que o motor trata (os mesmos de `python/entrada.py`); qualquer outro é no-op.
const EVENTOS: [&str; 10] = [
    "UserPromptSubmit",
    "SessionStart",
    "Stop",
    "StopFailure",
    "Notification",
    "PreToolUse",
    "PostToolUse",
    "SubagentStop",
    "FileChanged",
    "CwdChanged",
];

/// Kill switch: o mesmo de `entrada.desligado()` (variável ou arquivo).
fn desligado() -> bool {
    let var = std::env::var("ROTEADOR_DESLIGADO").unwrap_or_default();
    if matches!(
        var.trim().to_lowercase().as_str(),
        "1" | "true" | "sim" | "on"
    ) {
        return true;
    }
    // Mesma pasta de `entrada.desligado()`: `CLAUDE_CONFIG_DIR` (com `~`), senão a pessoal.
    let pessoal = || {
        let ordem = if cfg!(windows) {
            ["USERPROFILE", "HOME"]
        } else {
            ["HOME", "USERPROFILE"]
        };
        ordem
            .iter()
            .find_map(|n| std::env::var_os(n).filter(|v| !v.is_empty()))
            .map(PathBuf::from)
    };
    let base = match std::env::var("CLAUDE_CONFIG_DIR") {
        Ok(v) if !v.trim().is_empty() => {
            let v = v.trim();
            match v.strip_prefix("~/").or_else(|| v.strip_prefix("~\\")) {
                Some(resto) => pessoal().map(|h| h.join(resto)),
                None if v == "~" => pessoal(),
                None => Some(PathBuf::from(v)),
            }
        }
        _ => pessoal().map(|h| h.join(".claude")),
    };
    base.is_some_and(|b| b.join("roteador-desligado").exists())
}

/// Troca escapes `\\uD800`–`\\uDFFF` soltos (que o `json` do Python aceita e o `serde_json`
/// recusa) por `\\uFFFD`, para o evento não se perder (D50).
fn sem_surrogates_soltos(texto: &str) -> String {
    let re = regex::Regex::new(
        r"(\\*)\\u([dD][89abAB][0-9a-fA-F]{2})(\\u[dD][c-fC-F][0-9a-fA-F]{2})?|(\\*)\\u([dD][c-fC-F][0-9a-fA-F]{2})",
    );
    let Ok(re) = re else {
        return texto.to_string();
    };
    re.replace_all(texto, |m: &regex::Captures<'_>| {
        let inteiro = m.get(0).map(|g| g.as_str()).unwrap_or("");
        // Número ímpar de barras antes do `\u` = a barra do escape é literal; par = é escape.
        let barras = m.get(1).or(m.get(4)).map(|g| g.as_str().len()).unwrap_or(0);
        let par_valido = m.get(3).is_some();
        if barras % 2 == 1 || par_valido {
            return inteiro.to_string();
        }
        let prefixo = "\\".repeat(barras);
        format!("{prefixo}\\ufffd")
    })
    .into_owned()
}

/// JSON do evento como o `_ler_stdin` do Python: UTF-8 com troca, objeto ou vazio.
fn ler_evento() -> Value {
    let mut bruto = Vec::new();
    // Terminal: evento vazio (como o `_ler_stdin` do Python), em vez de esperar o Ctrl-D.
    if std::io::stdin().is_terminal() {
        return json!({});
    }
    let _ = std::io::stdin().read_to_end(&mut bruto);
    let texto = String::from_utf8_lossy(&bruto);
    if texto.trim().is_empty() {
        return json!({});
    }
    let lido = serde_json::from_str::<Value>(&texto)
        .or_else(|_| serde_json::from_str::<Value>(&sem_surrogates_soltos(&texto)));
    match lido {
        Ok(v @ Value::Object(_)) => v,
        _ => json!({}),
    }
}

fn inicio() -> Instant {
    static INICIO: OnceLock<Instant> = OnceLock::new();
    *INICIO.get_or_init(Instant::now)
}

/// Junta as saídas `hookSpecificOutput` (contexto concatenado, demais campos do último).
fn juntar_saidas(saidas: &[Option<Value>]) -> Option<Value> {
    let mut final_ = serde_json::Map::new();
    let mut contextos: Vec<String> = Vec::new();
    for saida in saidas.iter().flatten() {
        let Some(esp) = saida.get("hookSpecificOutput").and_then(Value::as_object) else {
            continue;
        };
        if let Some(ctx) = esp
            .get("additionalContext")
            .filter(|c| roteador_nucleo::json::verdadeiro(c))
        {
            contextos.push(roteador_nucleo::json::texto_py(ctx));
        }
        for (k, v) in esp {
            if k != "additionalContext" {
                final_.insert(k.clone(), v.clone());
            }
        }
    }
    if !contextos.is_empty() {
        final_.insert("additionalContext".into(), json!(contextos.join("\n\n")));
    }
    let tem_contexto = final_
        .get("additionalContext")
        .is_some_and(roteador_nucleo::json::verdadeiro);
    (tem_contexto || final_.len() > 1).then(|| json!({"hookSpecificOutput": final_}))
}

/// Equivalente ao `except Exception: pass` do `tratar_evento` do Python: com
/// `panic = "abort"` não há `catch_unwind`, mas o gancho de pânico roda antes do abort.
/// Registra o erro no `log.jsonl` da continuidade e sai com 0, sem saída (o stdout só é
/// escrito no fim do evento), para nunca derrubar a sessão.
fn instalar_guarda_de_panico(evento: &str) {
    let evento = evento.to_string();
    std::panic::set_hook(Box::new(move |info| {
        // Um segundo pânico dentro deste gancho abortaria; o registro é o melhor esforço.
        let local = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let c = caminhos::resolver();
        continuidade::Continuidade::nova(&c).registrar_log(
            "erro_interno",
            &[("gancho", json!(evento)), ("local", json!(local))],
        );
        std::process::exit(0);
    }));
}

/// `hook`: todos os eventos em Rust (o `tratar_evento` do Python). Nunca derruba a
/// sessão: só o `FileChanged` com despertar sai com 2.
fn comando_hook() -> i32 {
    if desligado() {
        return 0;
    }
    let entrada = ler_evento();
    let nome = entrada
        .get("hook_event_name")
        .cloned()
        .unwrap_or(Value::Null);
    if !roteador_nucleo::json::verdadeiro(&nome) {
        eprintln!("uso: roteador hook < JSON do evento do Claude Code");
        return 0;
    }
    let evento = nome.as_str().unwrap_or("");
    if !EVENTOS.contains(&evento) {
        return 0;
    }
    instalar_guarda_de_panico(evento);
    let c = caminhos::resolver();
    let (codigo, saida, aviso) = if evento == "UserPromptSubmit" {
        let saida_r = roteador::gancho(&c, &entrada, inicio());
        let (_, saida_c, _) = continuidade::Continuidade::nova(&c).gancho(&entrada);
        (0, juntar_saidas(&[saida_r, saida_c]), None)
    } else {
        continuidade::Continuidade::nova(&c).gancho(&entrada)
    };
    if let Some(texto) = aviso {
        let mut err = std::io::stderr();
        let _ = err.write_all(texto.as_bytes());
        let _ = err.flush();
    }
    if let Some(s) = saida {
        let mut out = std::io::stdout();
        let _ = out.write_all(roteador_nucleo::pyjson::compacto(&s).as_bytes());
        let _ = out.flush();
    }
    codigo_do_gancho(evento, codigo)
}

/// `config migrar` (o `comando_config` do Python).
fn comando_config(args: &[String]) -> i32 {
    if args.first().map(String::as_str) != Some("migrar") {
        eprintln!("uso: entrada.py config migrar");
        return 2;
    }
    let c = caminhos::resolver();
    let arquivo = c
        .config
        .clone()
        .unwrap_or_else(|| c.home.join("roteador.config.json"));
    let dados = match std::fs::read_to_string(&arquivo)
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()))
    {
        Ok(d) => d,
        Err(e) => {
            eprintln!("erro: {e}");
            return 1;
        }
    };
    let atual = config::VERSAO_ATUAL;
    if config::versao(&dados) >= atual {
        println!("{}: já está na v{atual}", arquivo.display());
        return 0;
    }
    roteador::migrar_config_no_arquivo(&arquivo, &dados);
    let nome = arquivo.file_name().and_then(|n| n.to_str()).unwrap_or("");
    println!(
        "{}: migrada para a v{atual} (backup em {nome}.v1.bak)",
        arquivo.display()
    );
    0
}

/// Contrato do gancho: só o `FileChanged` sai com 2 (despertar); qualquer outro código
/// vira 0 (um 2 bloquearia o prompt ou a ferramenta).
fn codigo_do_gancho(evento: &str, codigo: i32) -> i32 {
    if codigo == 2 && evento == "FileChanged" {
        2
    } else {
        0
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
            let raiz = std::env::var("ROTEADOR_RAIZ")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| c.projeto.clone());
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
            // Como `preparar_ambiente`: sem a variável, lê o manifesto do plugin.
            let plugin = std::env::var("ROTEADOR_VERSAO_PLUGIN")
                .ok()
                .filter(|v| !v.is_empty())
                .or_else(|| {
                    let m = caminhos::raiz_plugin()?
                        .join(".claude-plugin")
                        .join("plugin.json");
                    armazem::ler_json(&m)?
                        .get("version")?
                        .as_str()
                        .map(str::to_string)
                });
            println!(
                "motor {VERSAO_MOTOR} (rust) · plugin {}",
                plugin.as_deref().unwrap_or("?")
            );
            0
        }
        Comando::Hook { .. } => comando_hook(),
        Comando::Execucao { args } => execucao::main(&caminhos::resolver(), &args),
        Comando::Config { args } => comando_config(&args),
        Comando::Verificar { args } => {
            verificador::comando(&caminhos::resolver(), &args, desligado())
        }
        Comando::Instalar { args } => instalar::main(&args),
        Comando::Validar { args } => {
            let c = caminhos::resolver();
            match roteador::carregar_config(&c) {
                Ok(cfg) => biblioteca::comando_validar(&c, &cfg, &args),
                Err(erro) => configuracao_invalida(erro),
            }
        }
        Comando::Stubs { args } => {
            let c = caminhos::resolver();
            match roteador::carregar_config(&c) {
                Ok(cfg) => biblioteca::comando_stubs(&c, &cfg, &args),
                Err(erro) => configuracao_invalida(erro),
            }
        }
    }
}

fn main() -> ExitCode {
    let _ = inicio();
    let codigo = executar(Cli::parse());
    ExitCode::from(u8::try_from(codigo.clamp(0, 255)).unwrap_or(1))
}
