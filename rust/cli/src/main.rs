//! CLI do roteador (plano 49, fase 5).
//!
//! `hook` atende os ganchos do Claude Code; `verificar`, o agendador da continuidade; os
//! demais comandos são de uso manual ou do agente (`roteador --help`).

mod acompanhamento;
mod armazem;
mod atualizar;
mod avaliar;
mod biblioteca;
mod brutos;
mod caminhos;
mod catalogo;
mod classificador;
mod compactador;
mod consultas;
mod continuidade;
mod cota;
mod descoberta;
mod despacho;
mod economia;
mod execucao;
mod gastos;
mod instalar;
mod pausa;
mod relatorio;
mod relogio;
mod reserva;
mod retencao;
mod roteador;
mod segredos;
mod selecao;
mod sessao;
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
    /// Decisão pura a partir de um JSON no stdin (contrato conferido pelo corpus).
    Politica,
    /// Tarefas: listar [--todas] | mostrar <id> | fechar <id> [--abandonar].
    Tarefa {
        #[command(subcommand)]
        acao: Option<AcaoTarefa>,
    },
    /// Relatórios de tarefa: salvar | listar | buscar <palavras> | mostrar <id>.
    Relatorio {
        /// Projeto dono do estado (padrão: `CLAUDE_PROJECT_DIR`, senão a pasta atual).
        #[arg(long, global = true)]
        projeto: Option<PathBuf>,
        #[command(subcommand)]
        acao: Option<AcaoRelatorio>,
    },
    /// Modo do roteador (on | skills | sombra | off), o estado atual ou os controles de economia:
    /// `compactar <tokens|auto>`, `compactador <jev|claude>` e `direto <tokens|on|off>`.
    Modo {
        acao: Option<String>,
        valor: Option<String>,
    },
    /// Compacta a conversa sem resumo (evento `session.compact` no stdin; usado por
    /// `hooks/compactar.mjs`).
    Compactar,
    /// Linha de status do Claude Code (JSON da sessão no stdin).
    StatusLinha,
    /// Mascara segredos do texto do stdin.
    Mascarar,
    /// Versão do motor.
    Versao,
    /// Gancho do Claude Code (JSON do evento no stdin): roteador e continuidade.
    Hook {
        /// Ignorados (evita quebrar a sessão); um erro de argumento sairia com 2 e bloquearia.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, hide = true)]
        _resto: Vec<String>,
    },
    /// Estado da execução ponta a ponta.
    Execucao {
        /// Projeto dono do estado (padrão: `CLAUDE_PROJECT_DIR`, senão a pasta atual).
        #[arg(long)]
        projeto: Option<PathBuf>,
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
    /// Estado dos subagentes das sessões abertas: `subagentes [--sessao <id> | encerrar <id>...]`.
    Subagentes {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Atualização: `atualizar [--voltar | --estado | --adotar]`.
    Atualizar {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Confere a biblioteca de skills e a configuração.
    Validar {
        /// Teto, em caracteres, das descrições enviadas ao classificador.
        #[arg(long, default_value_t = biblioteca::TETO_PAYLOAD_PADRAO)]
        teto_payload: usize,
        /// Não exige a chave do classificador (CI, onde ela não deve existir).
        #[arg(long)]
        sem_chave: bool,
    },
    /// Declarações de um arquivo de código e as linhas de cada uma, para ler só o trecho necessário.
    Mapa { arquivo: PathBuf },
    /// Tokens e custo por dia, modelo, agente e tarefa, lidos das transcrições locais.
    Gastos {
        #[arg(long, default_value_t = 7)]
        dias: u32,
        /// Todos os projetos desta máquina, e não só o atual.
        #[arg(long)]
        todos: bool,
        #[arg(long)]
        json: bool,
    },
    /// Por que uma skill foi ou não indicada nas últimas decisões.
    Porque {
        skill: String,
        #[arg(long, default_value_t = 5)]
        ultimas: usize,
    },
    /// Calibração: roda casos com o classificador real e compara com o esperado. Não grava nada.
    Avaliar {
        /// Compara as decisões do modo `sombra` com o que as sessões usaram, sem rede.
        #[arg(long, conflicts_with = "casos")]
        sombra: bool,
        #[arg(long, default_value_t = 30, requires = "sombra")]
        dias: u32,
        /// JSON com os casos (padrão: `corpus/avaliar_casos.json` do plugin).
        casos: Option<PathBuf>,
    },
    /// Mostra as skills e os agentes achados, de onde vieram e o que ficou de fora.
    /// `catalogo enxugar` propõe esconder a descrição das skills sem uso.
    Catalogo {
        #[arg(value_parser = ["enxugar"])]
        acao: Option<String>,
        /// Período sem uso considerado por `enxugar`.
        #[arg(long, default_value_t = 30)]
        dias: u32,
        #[arg(long)]
        json: bool,
    },
    /// Gera os comandos de uso manual a partir da biblioteca.
    Stubs {
        /// Só confere: sai com 1 se algum stub estiver fora de sincronia.
        #[arg(long)]
        check: bool,
    },
    /// Prepara um projeto e, se pedido, o agendador (systemd, cron ou schtasks).
    #[command(disable_help_flag = true)]
    Instalar {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

#[derive(Subcommand)]
enum AcaoRelatorio {
    /// Grava o relatório da tarefa, com os quatro tópicos em markdown no stdin.
    Salvar {
        #[arg(long)]
        tarefa: String,
        #[arg(long, value_parser = roteador_nucleo::relatorio::TIPOS)]
        tipo: String,
        /// `concluida` fecha a tarefa; as outras a mantêm aberta.
        #[arg(long, value_parser = roteador_nucleo::relatorio::SITUACOES)]
        situacao: String,
        /// Padrão: a linha `# …` do texto ou o título da tarefa.
        #[arg(long)]
        titulo: Option<String>,
    },
    Listar {
        #[arg(long)]
        dias: Option<u32>,
        #[arg(long, value_parser = roteador_nucleo::relatorio::TIPOS)]
        tipo: Option<String>,
    },
    Buscar {
        #[arg(required = true)]
        palavras: Vec<String>,
    },
    Mostrar {
        id: String,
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
    let entrada = politica::Entrada {
        texto: dados.get("texto").and_then(Value::as_str).unwrap_or(""),
        anterior: dados.get("anterior").filter(|a| a.is_object()),
        nivel_forcado: dados.get("nivel_forcado").and_then(texto),
        skill_forcada: dados.get("skill_forcada").and_then(texto),
        fase_skill: dados.get("fase_skill").and_then(texto),
    };
    let decisao = match dados
        .get("falha")
        .filter(|f| roteador_nucleo::json::verdadeiro(f))
    {
        Some(falha) => politica::decisao_de_falha(&cfg, falha, &entrada),
        None => {
            let respostas = dados
                .get("respostas")
                .filter(|r| r.is_object())
                .cloned()
                .unwrap_or_else(|| json!({}));
            politica::decidir(&cfg, &respostas, &entrada)
        }
    };
    // Chaves em ordem alfabética na saída.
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

/// Eventos que o motor trata; qualquer outro é no-op.
const EVENTOS: [&str; 11] = [
    "PreCompact",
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

/// Kill switch: variável ou arquivo.
fn desligado() -> bool {
    let var = std::env::var("ROTEADOR_DESLIGADO").unwrap_or_default();
    if matches!(
        var.trim().to_lowercase().as_str(),
        "1" | "true" | "sim" | "on"
    ) {
        return true;
    }
    // Pasta: `CLAUDE_CONFIG_DIR` (com `~`), senão a pessoal.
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

/// Troca escapes `\\uD800`–`\\uDFFF` soltos (que o `serde_json`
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

/// JSON do evento: UTF-8 com troca, objeto ou vazio.
fn ler_evento() -> Value {
    let mut bruto = Vec::new();
    // Terminal: evento vazio, em vez de esperar o Ctrl-D.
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
            contextos.push(roteador_nucleo::json::texto_simples(ctx));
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

/// Nenhum pânico derruba a sessão: com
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

/// Motor (`bin/roteador`, fora do git) e plugin (atualizado pelo marketplace) em versões
/// diferentes: os ganchos chamam um motor que pode não conhecer o que o plugin espera.
fn falta_atualizar_motor() -> Option<String> {
    let plugin = roteador::versao_plugin().filter(|v| v != VERSAO_MOTOR)?;
    Some(texto_de_versoes(VERSAO_MOTOR, &plugin))
}

fn texto_de_versoes(motor: &str, plugin: &str) -> String {
    // O canal troca os dois juntos; o conserto à mão muda conforme o lado que ficou para trás.
    let (antigo, conserto) = if atualizar::maior(motor, plugin) {
        (
            "plugin",
            "atualize-o com `claude plugin update roteador@roteador-claude`".to_string(),
        )
    } else {
        (
            "motor",
            format!("ponha em `bin/` da pasta do plugin o binário do pacote {plugin}, das releases do GitHub"),
        )
    };
    format!(
        "o motor é {motor} e o plugin é {plugin}: o {antigo} ficou para trás. Rode `roteador \
         atualizar --adotar`, que passa a trocar os dois juntos, ou {conserto}. Confira com \
         `roteador versao` e abra uma sessão nova"
    )
}

/// Avisos ao usuário no início da sessão: sem a chave do classificador (o roteador só aplica
/// atalhos e padrões) e motor de outra versão. Na compactação, não: repetiriam no meio do trabalho.
fn com_avisos_de_inicio(
    c: &caminhos::Caminhos,
    entrada: &Value,
    saida: Option<Value>,
) -> Option<Value> {
    if entrada.get("source").and_then(Value::as_str) == Some("compact") {
        return saida;
    }
    let Some(cfg) = roteador::carregar_config(c)
        .ok()
        .filter(|cfg| roteador::ler_modo(c, cfg) != "off")
    else {
        return saida;
    };
    let avisos: Vec<String> = [segredos::falta(c, &cfg), falta_atualizar_motor()]
        .into_iter()
        .flatten()
        .chain(atualizar::avisos(c))
        .map(|a| format!("roteador: {a}"))
        .collect();
    if avisos.is_empty() {
        return saida;
    }
    let mut com = saida
        .and_then(|s| s.as_object().cloned())
        .unwrap_or_default();
    com.insert("systemMessage".into(), json!(avisos.join("\n")));
    Some(Value::Object(com))
}

/// `hook`: todos os eventos. Nunca derruba a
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
    if evento == "PreCompact" {
        // Texto puro: o Claude Code o usa como instrução do resumo.
        if let Ok(cfg) = roteador::carregar_config(&c) {
            let mut out = std::io::stdout();
            let _ = out.write_all(economia::instrucoes_do_resumo(&c, &cfg, &entrada).as_bytes());
            let _ = out.flush();
        }
        return 0;
    }
    let (codigo, saida, aviso) = if evento == "UserPromptSubmit" {
        let saida_r = roteador::gancho(&c, &entrada, inicio());
        let (_, saida_c, _) = continuidade::Continuidade::nova(&c).gancho(&entrada);
        (0, juntar_saidas(&[saida_r, saida_c]), None)
    } else if evento == "PreToolUse" {
        let cfg = roteador::carregar_config(&c).ok();
        let devolvido = cfg
            .as_ref()
            .and_then(|cfg| despacho::devolver(&c, cfg, &entrada));
        if devolvido.is_some() {
            (0, devolvido, None)
        } else {
            // Só o que vai abrir é contado: a continuidade pode recusar pelo worktree.
            let (codigo, saida, aviso) = continuidade::Continuidade::nova(&c).gancho(&entrada);
            let saida = saida.or_else(|| despacho::antes(&c, cfg.as_ref()?, &entrada));
            (codigo, saida, aviso)
        }
    } else {
        continuidade::Continuidade::nova(&c).gancho(&entrada)
    };
    let saida = if evento == "SessionStart" {
        com_avisos_de_inicio(&c, &entrada, saida)
    } else {
        saida
    };
    if let Some(texto) = aviso {
        let mut err = std::io::stderr();
        let _ = err.write_all(texto.as_bytes());
        let _ = err.flush();
    }
    if let Some(s) = saida {
        let mut out = std::io::stdout();
        let _ = out.write_all(roteador_nucleo::formato::compacto(&s).as_bytes());
        let _ = out.flush();
    }
    if evento == "SessionStart" {
        if let Ok(cfg) = roteador::carregar_config(&c) {
            if roteador::ler_modo(&c, &cfg) != "off" {
                retencao::limpar(&c, &cfg);
                atualizar::lancar_se_vencida(&c);
            }
        }
    }
    codigo_do_gancho(evento, codigo)
}

/// `config migrar`.
fn comando_config(args: &[String]) -> i32 {
    if args.first().map(String::as_str) != Some("migrar") {
        eprintln!("uso: roteador config migrar");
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

fn comando_relatorio(projeto: Option<PathBuf>, acao: Option<AcaoRelatorio>) -> i32 {
    if let Some(p) = projeto.as_ref().filter(|p| !p.is_dir()) {
        eprintln!("erro: projeto não encontrado: {}", p.display());
        return 1;
    }
    let c = caminhos::resolver_em(projeto);
    let cfg = match roteador::carregar_config(&c) {
        Ok(cfg) => cfg,
        Err(erro) => return configuracao_invalida(erro),
    };
    match acao.unwrap_or(AcaoRelatorio::Listar {
        dias: None,
        tipo: None,
    }) {
        AcaoRelatorio::Salvar {
            tarefa,
            tipo,
            situacao,
            titulo,
        } => {
            let pedido = relatorio::Salvar {
                tarefa: &tarefa,
                tipo: &tipo,
                situacao: &situacao,
                titulo: titulo.as_deref(),
            };
            relatorio::salvar(&c, &cfg, &pedido, &ler_stdin())
        }
        AcaoRelatorio::Listar { dias, tipo } => relatorio::listar(&c, &cfg, dias, tipo.as_deref()),
        AcaoRelatorio::Buscar { palavras } => relatorio::buscar(&c, &cfg, &palavras),
        AcaoRelatorio::Mostrar { id } => relatorio::mostrar(&c, &cfg, &id),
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
        Comando::Relatorio { projeto, acao } => comando_relatorio(projeto, acao),
        Comando::Modo { acao, valor } => {
            let c = caminhos::resolver();
            let cfg = carregar_config(&c);
            let raiz = std::env::var("ROTEADOR_RAIZ")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| c.projeto.clone());
            let acao = acao.unwrap_or_else(|| "status".into());
            match acao.as_str() {
                "compactar" => economia::compactar(&c, &cfg, valor.as_deref()),
                "compactador" => economia::compactador(&c, &cfg, valor.as_deref()),
                "direto" => economia::direto(&c, &cfg, valor.as_deref()),
                _ if valor.is_some() => {
                    eprintln!("erro: `{acao}` não aceita valor (use `compactar`, `compactador` ou `direto`)");
                    2
                }
                _ => status::modo(&c, &cfg, &raiz, &acao),
            }
        }
        Comando::Compactar => {
            if desligado() {
                println!("{}", json!({"motivo": "desligado"}));
                return 0;
            }
            compactador::comando(&caminhos::resolver(), &ler_evento())
        }
        Comando::StatusLinha => {
            let c = caminhos::resolver();
            let entrada = ler_stdin_json();
            println!("{}", status::status_linha(&c, &entrada));
            cota::guardar(&c, &entrada);
            0
        }
        Comando::Mascarar => {
            print!("{}", mascarar(&ler_stdin()));
            0
        }
        Comando::Versao => {
            // Como `preparar_ambiente`: sem a variável, lê o manifesto do plugin.
            let plugin = roteador::versao_plugin();
            println!(
                "motor {VERSAO_MOTOR} (rust) · plugin {}",
                plugin.as_deref().unwrap_or("?")
            );
            0
        }
        Comando::Hook { .. } => comando_hook(),
        Comando::Execucao { projeto, args } => {
            if let Some(p) = projeto.as_ref().filter(|p| !p.is_dir()) {
                eprintln!("erro: projeto não encontrado: {}", p.display());
                return 1;
            }
            execucao::main(&caminhos::resolver_em(projeto), &args)
        }
        Comando::Config { args } => comando_config(&args),
        Comando::Verificar { args } => {
            verificador::comando(&caminhos::resolver(), &args, desligado())
        }
        Comando::Subagentes { args } => acompanhamento::comando(&caminhos::resolver(), &args),
        Comando::Atualizar { args } => {
            atualizar::comando(&caminhos::resolver(), &args, desligado())
        }
        Comando::Instalar { args } => instalar::main(&args),
        Comando::Validar {
            teto_payload,
            sem_chave,
        } => {
            let c = caminhos::resolver();
            match roteador::carregar_config(&c) {
                Ok(cfg) => biblioteca::comando_validar(&c, &cfg, teto_payload, sem_chave),
                Err(erro) => configuracao_invalida(erro),
            }
        }
        Comando::Mapa { arquivo } => consultas::mapa(&arquivo),
        Comando::Gastos { dias, todos, json } => {
            let c = caminhos::resolver();
            match roteador::carregar_config(&c) {
                Ok(cfg) => gastos::comando(&c, &cfg, dias, todos, json),
                Err(erro) => configuracao_invalida(erro),
            }
        }
        Comando::Porque { skill, ultimas } => {
            let c = caminhos::resolver();
            match roteador::carregar_config(&c) {
                Ok(cfg) => consultas::porque(&c, &cfg, &skill, ultimas),
                Err(erro) => configuracao_invalida(erro),
            }
        }
        Comando::Avaliar {
            sombra: true, dias, ..
        } => consultas::sombra(&caminhos::resolver(), dias),
        Comando::Avaliar { casos, .. } => {
            let c = caminhos::resolver();
            match roteador::carregar_config(&c) {
                Ok(cfg) => avaliar::comando(&c, &cfg, casos),
                Err(erro) => configuracao_invalida(erro),
            }
        }
        Comando::Catalogo {
            acao: Some(_),
            dias,
            ..
        } => gastos::enxugar(&caminhos::resolver(), dias),
        Comando::Catalogo { json, .. } => {
            let c = caminhos::resolver();
            match roteador::carregar_config(&c) {
                Ok(cfg) => biblioteca::comando_catalogo(&c, &cfg, json),
                Err(erro) => configuracao_invalida(erro),
            }
        }
        Comando::Stubs { check } => {
            let c = caminhos::resolver();
            match roteador::carregar_config(&c) {
                Ok(cfg) => biblioteca::comando_stubs(&c, &cfg, check),
                Err(erro) => configuracao_invalida(erro),
            }
        }
    }
}

fn main() -> ExitCode {
    let _ = inicio();
    let codigo = atualizar::como_lancador().unwrap_or_else(|| executar(Cli::parse()));
    ExitCode::from(u8::try_from(codigo.clamp(0, 255)).unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::texto_de_versoes;

    #[test]
    fn aviso_diz_qual_lado_ficou_para_tras_e_como_corrigir() {
        let t = texto_de_versoes("0.9.0", "0.10.0");
        assert!(t.contains("o motor ficou para trás") && t.contains("pacote 0.10.0"));
        let t = texto_de_versoes("0.10.0", "0.9.0");
        assert!(t.contains("o plugin ficou para trás") && t.contains("claude plugin update"));
        assert!(t.contains("roteador atualizar --adotar"));
    }
}
