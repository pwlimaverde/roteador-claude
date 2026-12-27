//! Verificador da continuidade (agendador): `roteador verificar`.
//!
//! Seleciona as sessões paradas por limite cujo horário chegou, recupera as que ficaram em
//! `retomando` sem trabalhador vivo e retoma cada uma com `claude -p --resume`, no máximo
//! `max_retomadas_paralelas` ao mesmo tempo. Cada retomada roda num trabalhador destacado
//! (o próprio binário com `verificar --sessao <sid>`) ou, sob uma unit systemd que mataria o
//! filho, no próprio processo em threads. Duas travas: a global (`verificar.lock`, espera 0)
//! cobre só a seleção; a da sessão (`retomar-<sid>.lock`, espera 0) impede duas retomadas da
//! mesma sessão. Estado e log são os dos ganchos.
//!
//! O `claude -p` passa pela porta [`Executor`]: o adaptador real usa `std::process::Command`
//! com prazo; os testes usam um executor falso.

use crate::armazem::{nome_do_erro, travar};
use crate::caminhos::Caminhos;
use crate::continuidade::{
    agora_iso, curto, de_iso, iso, minutos, norm, num, processo_vivo, proj, resumo,
    turnos_de_recado, Continuidade, Falha, ENV_ORIGEM, MARCA,
};
use crate::relogio::{agora, hora_local, reset_do_texto};
use crate::{economia, execucao, relatorio, tarefas};
use roteador_nucleo::json::{campo, lista_mut, numero, objeto_mut, ou, texto_simples, verdadeiro};
use roteador_nucleo::mascarar::mascarar;
use roteador_nucleo::tempo::escrever_iso;
use roteador_nucleo::texto::{cortar, fatiar, final_de, splitlines, strip};
use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

/// Prazo para a sessão original acordada começar a trabalhar, antes do fork.
const ESPERA_DA_ORIGINAL_S: i64 = 10 * 60;

/// Teto da espera do `claude -p` por tarefas em segundo plano (em ms).
pub const ENV_ESPERA_SEGUNDO_PLANO: &str = "CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS";
const MARGEM_ESPERA_MIN: f64 = 10.0;
/// Relatório injetado e não confirmado por um `Stop` volta para a fila depois disto.
const PRAZO_CONFIRMACAO_MIN: i64 = 30;
const LIMITE_RELATORIO: usize = 5000;
/// Quanto o ponto salvo pode anteceder o limite na retomada limpa. A pausa pela cota grava o ponto
/// pouco antes de parar; mais que isto, houve trabalho que ele não conta.
const PONTO_ANTES_DO_LIMITE_S: i64 = 10 * 60;

// ------------------------------------------------------------ executor
/// Por que o comando não terminou normalmente.
#[derive(Debug, PartialEq, Eq)]
pub enum FalhaExecucao {
    /// O prazo venceu (o processo foi morto).
    Prazo,
    /// Não foi possível iniciar (código curto do erro).
    Inicio(&'static str),
}

/// Resultado de um comando que terminou.
#[derive(Debug, Default)]
pub struct Saida {
    pub codigo: i64,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Porta do executor do `claude -p` (e de qualquer comando com prazo).
pub trait Executor: Sync {
    fn executar(
        &self,
        comando: &[String],
        cwd: Option<&Path>,
        ambiente: &[(String, String)],
        prazo: Duration,
    ) -> Result<Saida, FalhaExecucao>;
}

/// Adaptador real: `std::process::Command`, stdin vazio, saídas capturadas, prazo total.
pub struct ExecutorReal;

#[cfg(unix)]
fn codigo_de(status: std::process::ExitStatus) -> i64 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .map(i64::from)
        .or_else(|| status.signal().map(|s| -i64::from(s)))
        .unwrap_or(-1)
}

#[cfg(not(unix))]
fn codigo_de(status: std::process::ExitStatus) -> i64 {
    status.code().map(i64::from).unwrap_or(-1)
}

fn sem_janela(comando: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        comando.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    let _ = comando;
}

/// Processo que sobrevive ao fim deste.
pub fn destacar(cmd: &mut Command) {
    #[cfg(unix)]
    {
        // Grupo de processos próprio: um sinal ao grupo de quem lançou não o alcança.
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW
        cmd.creation_flags(0x0000_0008 | 0x0000_0200 | 0x0800_0000);
    }
}

impl Executor for ExecutorReal {
    fn executar(
        &self,
        comando: &[String],
        cwd: Option<&Path>,
        ambiente: &[(String, String)],
        prazo: Duration,
    ) -> Result<Saida, FalhaExecucao> {
        let Some((programa, args)) = comando.split_first() else {
            return Err(FalhaExecucao::Inicio("valor_invalido"));
        };
        let mut cmd = Command::new(programa);
        cmd.args(args)
            .envs(ambiente.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(pasta) = cwd {
            cmd.current_dir(pasta);
        }
        sem_janela(&mut cmd);
        let limite = Instant::now() + prazo;
        let mut filho = cmd
            .spawn()
            .map_err(|e| FalhaExecucao::Inicio(nome_do_erro(&e)))?;
        // As saídas são lidas em threads (um pipe cheio travaria o filho). O
        // prazo vale até as duas fecharem: um neto
        // que segure o pipe também estoura o prazo.
        let (tx, rx) = mpsc::channel::<(u8, Vec<u8>)>();
        let leitores: [(u8, Option<Box<dyn Read + Send>>); 2] = [
            (
                1,
                filho
                    .stdout
                    .take()
                    .map(|s| Box::new(s) as Box<dyn Read + Send>),
            ),
            (
                2,
                filho
                    .stderr
                    .take()
                    .map(|s| Box::new(s) as Box<dyn Read + Send>),
            ),
        ];
        for (qual, leitor) in leitores {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                if let Some(mut l) = leitor {
                    let _ = l.read_to_end(&mut bytes);
                }
                let _ = tx.send((qual, bytes));
            });
        }
        drop(tx);
        let mut saida = Saida::default();
        let mut lidos = 0;
        while lidos < 2 {
            let resta = limite.saturating_duration_since(Instant::now());
            match rx.recv_timeout(resta) {
                Ok((1, b)) => {
                    saida.stdout = b;
                    lidos += 1;
                }
                Ok((_, b)) => {
                    saida.stderr = b;
                    lidos += 1;
                }
                Err(_) => {
                    let _ = filho.kill();
                    let _ = filho.wait();
                    return Err(FalhaExecucao::Prazo);
                }
            }
        }
        loop {
            match filho.try_wait() {
                Ok(Some(status)) => {
                    saida.codigo = codigo_de(status);
                    return Ok(saida);
                }
                Ok(None) if Instant::now() < limite => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Ok(None) => {
                    let _ = filho.kill();
                    let _ = filho.wait();
                    return Err(FalhaExecucao::Prazo);
                }
                Err(e) => return Err(FalhaExecucao::Inicio(nome_do_erro(&e))),
            }
        }
    }
}

// ------------------------------------------------------------ utilidades
/// Saída do modo CLI; erro de escrita (pipe fechado) é ignorado.
fn escrever(texto: &str) {
    let mut out = io::stdout();
    let _ = writeln!(out, "{texto}");
    let _ = out.flush();
}

fn curto_s(sid: &str) -> String {
    texto_simples(&curto(&json!(sid)))
}

/// `int(s.get("retomada_pid") or 0)`, com 0 para o que não for número.
pub(crate) fn pid_de(s: &Value) -> i64 {
    match campo(s, "retomada_pid") {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64))
            .unwrap_or(0),
        Value::String(t) => t.trim().parse().unwrap_or(0),
        Value::Bool(true) => 1,
        _ => 0,
    }
}

/// `int(cfg[chave])` (truncado), 0 se não for número.
fn inteiro(cfg: &Map<String, Value>, chave: &str) -> i64 {
    num(cfg, chave).trunc() as i64
}

/// Valor da configuração como texto.
fn texto_cfg(cfg: &Map<String, Value>, chave: &str) -> String {
    texto_simples(cfg.get(chave).unwrap_or(&Value::Null))
}

/// Texto do valor ou, se vazio, o padrão.
fn ou_texto(v: &Value, padrao: &str) -> String {
    if verdadeiro(v) {
        texto_simples(v)
    } else {
        padrao.to_string()
    }
}

/// `x + 1` mantendo o tipo (inteiro ou decimal); ausente vale 0.
fn mais_um(v: Option<&Value>) -> Value {
    match v {
        Some(Value::Number(n)) if n.is_f64() => json!(n.as_f64().unwrap_or(0.0) + 1.0),
        Some(Value::Number(n)) => json!(n.as_i64().unwrap_or(0) + 1),
        _ => json!(1),
    }
}

/// `"\n".join` dos relatórios: texto mascarado, sem espaço nas pontas, até 5.000 caracteres.
fn texto_relatorio(texto: &str) -> String {
    cortar(strip(&mascarar(texto)), LIMITE_RELATORIO)
}

/// `agora():%Y%m%d%H%M%S` em UTC.
fn carimbo(segundos: i64) -> String {
    escrever_iso(segundos)
        .chars()
        .take(19)
        .filter(char::is_ascii_digit)
        .collect()
}

/// Há conversa posterior a `desde` que não seja erro da API nem turno aberto pelo próprio
/// roteador (`recados`)?
fn transcript_avancou(caminho: &Value, desde: i64, recados: &[(i64, i64)]) -> bool {
    let Some(caminho) = caminho.as_str() else {
        return false;
    };
    for linha in crate::continuidade::cauda(caminho, 256_000).iter().rev() {
        let Ok(dado @ Value::Object(_)) = serde_json::from_str::<Value>(linha) else {
            continue;
        };
        if !matches!(campo(&dado, "type").as_str(), Some("user" | "assistant")) {
            continue;
        }
        let Some(quando) = de_iso(campo(&dado, "timestamp")) else {
            continue;
        };
        if quando <= desde {
            return false;
        }
        let do_recado = recados
            .iter()
            .any(|(de, ate)| (*de..=*ate).contains(&quando));
        if !do_recado && !verdadeiro(campo(&dado, "isApiErrorMessage")) {
            return true;
        }
    }
    false
}

/// Pasta pessoal do usuário.
fn pasta_pessoal() -> Option<PathBuf> {
    let ordem = if cfg!(windows) {
        ["USERPROFILE", "HOME"]
    } else {
        ["HOME", "USERPROFILE"]
    };
    ordem
        .iter()
        .find_map(|n| std::env::var_os(n).filter(|v| !v.is_empty()))
        .map(PathBuf::from)
}

#[cfg(unix)]
fn executavel(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn executavel(p: &Path) -> bool {
    p.is_file()
}

/// `shutil.which(nome)`.
fn which(nome: &str) -> Option<PathBuf> {
    let caminho = std::env::var_os("PATH")?;
    // Entrada relativa do PATH valeria dentro do projeto.
    std::env::split_paths(&caminho)
        .filter(|d| d.is_absolute())
        .map(|d| d.join(nome))
        .find(|p| executavel(p))
}

/// O `claude` da retomada: `claude_bin` da configuração, senão o do PATH ou `~/.local/bin`.
pub fn localizar_claude(cfg: &Map<String, Value>) -> Option<String> {
    let bin = cfg.get("claude_bin").unwrap_or(&Value::Null);
    if verdadeiro(bin) {
        return Some(texto_simples(bin));
    }
    // No Windows só o executável nativo: um `claude.cmd` (npm) passaria a instrução pelo
    // cmd.exe, que reinterpreta & | % ^ e aspas.
    let nome = if cfg!(windows) {
        "claude.exe"
    } else {
        "claude"
    };
    let local = pasta_pessoal().map(|h| h.join(".local").join("bin").join(nome));
    [which(nome), local]
        .into_iter()
        .flatten()
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

/// Unit systemd que contém este processo (lida do cgroup), se houver.
fn unidade_systemd() -> Option<String> {
    let texto = std::fs::read_to_string("/proc/self/cgroup").ok()?;
    splitlines(&texto).into_iter().find_map(|linha| {
        let ultimo = linha.rsplit('/').next().unwrap_or("");
        ultimo.ends_with(".service").then(|| ultimo.to_string())
    })
}

/// Linux: o kernel mata o trabalhador antes da produção sob pressão de memória.
fn ajustar_oom(cfg: &Map<String, Value>) {
    if cfg!(windows) {
        return;
    }
    let valor = match cfg.get("oom_score_adj_trabalhador") {
        None | Some(Value::Null) => return,
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok(),
        Some(Value::Bool(b)) => Some(i64::from(*b)),
        _ => None,
    };
    if let Some(v) = valor {
        let _ = std::fs::write("/proc/self/oom_score_adj", v.to_string());
    }
}

// ------------------------------------------------------------ verificador
/// Dados que a primeira fase de `tratar` (sob a trava) passa à execução.
struct Preparo {
    copia: Map<String, Value>,
    execucoes: Vec<Value>,
    fork: bool,
    /// Ponto da tarefa, quando a retomada é numa conversa limpa.
    ponto: Option<String>,
    nome: String,
    enviar: Vec<String>,
    antes: Vec<(String, Value, Value)>,
    inicio: Option<i64>,
}

pub struct Verificador<'a> {
    c: &'a Caminhos,
    executor: &'a dyn Executor,
}

impl<'a> Verificador<'a> {
    pub fn novo(c: &'a Caminhos, executor: &'a dyn Executor) -> Self {
        Verificador { c, executor }
    }

    fn cont(&self) -> Continuidade<'a> {
        Continuidade::nova(self.c)
    }

    /// `verificar [--seco]`: seleção sob a trava global e retomadas fora dela.
    pub fn verificar(&self, seco: bool) -> Result<i32, Falha> {
        let cont = self.cont();
        let cfg = cont.carregar_config();
        let inline = match travar(&cont.dir().join("verificar.lock"), Duration::ZERO) {
            Ok(_trava) => self.selecionar(&cfg, seco)?,
            Err(e) if e.kind() == io::ErrorKind::TimedOut => {
                escrever("continuidade: outra verificação em andamento; nada a fazer.");
                return Ok(0);
            }
            Err(e) => return Err(e.into()),
        };
        if !inline.is_empty() {
            self.retomar_em_threads(&inline, &cfg);
        }
        Ok(0)
    }

    /// Trabalhador destacado (`verificar --sessao <sid>`): uma sessão, com prazo próprio.
    pub fn retomar(&self, sid: &str) -> i32 {
        let cfg = self.cont().carregar_config();
        ajustar_oom(&cfg);
        self.retomar_com_trava(sid, &cfg);
        0
    }

    /// (destacar, motivo). Sob systemd, o filho só sobrevive ao fim do serviço com
    /// `KillMode=process` (ou `none`).
    pub fn modo_de_lancamento(&self, cfg: &Map<String, Value>) -> (bool, String) {
        if let Some(Value::Bool(b)) = cfg.get("retomada_destacada") {
            return (*b, "configuracao".into());
        }
        if cfg!(windows) || std::env::var_os("INVOCATION_ID").is_none_or(|v| v.is_empty()) {
            return (true, "fora_do_systemd".into());
        }
        let Some(unidade) = unidade_systemd() else {
            return (true, "sem_unit".into());
        };
        let comando = [
            "systemctl".to_string(),
            "show".into(),
            "--property=KillMode".into(),
            "--value".into(),
            unidade,
        ];
        let modo = match self
            .executor
            .executar(&comando, None, &[], Duration::from_secs(5))
        {
            Ok(s) => strip(&String::from_utf8_lossy(&s.stdout)).to_string(),
            Err(_) => return (false, "killmode_desconhecido".into()),
        };
        if modo == "process" || modo == "none" {
            return (true, format!("killmode_{modo}"));
        }
        let rotulo = if modo.is_empty() {
            "desconhecido"
        } else {
            &modo
        };
        (false, format!("killmode_{rotulo}"))
    }

    /// Lança `<binário> verificar --sessao <sid>` fora da sessão do verificador; devolve o PID.
    fn lancar_trabalhador(&self, cont: &Continuidade<'_>, sid: &str) -> Option<u32> {
        let exe = std::env::current_exe();
        let resultado = exe.and_then(|exe| {
            let mut cmd = Command::new(exe);
            cmd.args(["verificar", "--sessao", sid])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            destacar(&mut cmd);
            cmd.spawn()
        });
        match resultado {
            Ok(filho) => Some(filho.id()),
            Err(e) => {
                cont.registrar_log(
                    "retomada_lancamento_falhou",
                    &[
                        ("sessao", json!(curto_s(sid))),
                        ("erro", json!(nome_do_erro(&e))),
                    ],
                );
                None
            }
        }
    }

    /// Seleciona as sessões vencidas e lança as retomadas; devolve as que rodam aqui.
    fn selecionar(&self, cfg: &Map<String, Value>, seco: bool) -> Result<Vec<String>, Falha> {
        let (destacar, motivo) = if seco {
            (false, "seco".to_string())
        } else {
            self.modo_de_lancamento(cfg)
        };
        let mut cont = self.cont();
        let (inline, sinais, vencidas) = cont.com_estado(!seco, |cont, estado| {
            let momento = agora();
            if !seco {
                estado.insert("ultima_verificacao".into(), agora_iso());
                let vencidos = cont.devolver_pendentes(
                    estado,
                    None,
                    Some(momento - PRAZO_CONFIRMACAO_MIN * 60),
                );
                if !vencidos.is_empty() {
                    cont.registrar_log(
                        "relatorio_devolvido",
                        &[
                            ("ids", json!(vencidos)),
                            ("motivo", json!("sem_confirmacao")),
                        ],
                    );
                }
            }
            let mut vencidas: Vec<String> = objeto_mut(estado, "sessoes")
                .iter()
                .filter(|(_, s)| {
                    campo(s, "situacao").as_str() == Some("limite")
                        && de_iso(campo(s, "proxima_verificacao")).unwrap_or(momento) <= momento
                })
                .map(|(k, _)| k.clone())
                .collect();
            // Sessão em "retomando" sem trabalhador vivo: PID gravado e morto, ou, sem PID
            // (verificador antigo), além do prazo da retomada.
            let prazo_vencido = (minutos(cfg, "timeout_retomada_min") + 30.0 * 60.0) as i64;
            for (sid, s) in objeto_mut(estado, "sessoes").iter_mut() {
                if campo(s, "situacao").as_str() != Some("retomando") {
                    continue;
                }
                let inicio = de_iso(campo(s, "retomada_iniciada_em"));
                let pid = pid_de(s);
                let morto =
                    pid != 0 && !processo_vivo(pid) && inicio.is_none_or(|i| momento - i > 60);
                let vencido = inicio.is_some_and(|i| momento - i > prazo_vencido);
                if morto || (pid == 0 && vencido) {
                    if let Some(m) = s.as_object_mut() {
                        m.insert("situacao".into(), json!("limite"));
                        m.insert("proxima_verificacao".into(), iso(Some(momento)));
                        m.shift_remove("retomada_pid");
                    }
                    if !seco {
                        cont.registrar_log(
                            "retomada_recuperada",
                            &[
                                ("sessao", json!(curto_s(sid))),
                                ("pid", if pid != 0 { json!(pid) } else { Value::Null }),
                            ],
                        );
                    }
                    vencidas.push(sid.clone());
                }
            }
            vencidas.extend(cont.continuacoes_perdidas(estado));
            let sinais = if seco {
                Vec::new()
            } else {
                cont.acompanhar(estado, cfg);
                let mut destinos = self.sessoes_a_sinalizar(cont, estado, cfg);
                destinos.extend(cont.destinos_de_recados(estado, cfg));
                destinos.sort();
                destinos.dedup();
                destinos
            };
            let rodando: Vec<String> = objeto_mut(estado, "sessoes")
                .iter()
                .filter(|(_, s)| {
                    let pid = pid_de(s);
                    pid != 0 && processo_vivo(pid)
                })
                .map(|(k, _)| k.clone())
                .collect();
            let vagas = (inteiro(cfg, "max_retomadas_paralelas") - rodando.len() as i64).max(0);
            let candidatas: Vec<String> = vencidas
                .iter()
                .filter(|s| !rodando.contains(s))
                .cloned()
                .collect();
            let corte = (vagas as usize).min(candidatas.len());
            let (lancar, negadas) = candidatas.split_at(corte);
            let mut inline = Vec::new();
            if !seco {
                for sid in negadas {
                    cont.registrar_log(
                        "retomada_paralela_negada",
                        &[
                            ("sessao", json!(curto_s(sid))),
                            ("rodando", json!(rodando.len())),
                        ],
                    );
                    escrever(&format!(
                        "continuidade: {} -> espera (limite de {} retomadas)",
                        curto_s(sid),
                        texto_cfg(cfg, "max_retomadas_paralelas")
                    ));
                }
                for sid in lancar {
                    if !destacar {
                        inline.push(sid.clone());
                        continue;
                    }
                    match self.lancar_trabalhador(cont, sid) {
                        Some(pid) => {
                            if let Some(Value::Object(s)) =
                                objeto_mut(estado, "sessoes").get_mut(sid)
                            {
                                s.insert("retomada_pid".into(), json!(pid));
                                s.insert("retomada_lancada_em".into(), agora_iso());
                            }
                            cont.registrar_log(
                                "retomada_lancada",
                                &[("sessao", json!(curto_s(sid))), ("pid", json!(pid))],
                            );
                            escrever(&format!(
                                "continuidade: {} -> trabalhador {pid}",
                                curto_s(sid)
                            ));
                        }
                        None => inline.push(sid.clone()),
                    }
                }
                if !inline.is_empty() {
                    let curtos: Vec<String> = inline.iter().map(|s| curto_s(s)).collect();
                    cont.registrar_log(
                        "retomada_inline",
                        &[("sessoes", json!(curtos)), ("motivo", json!(motivo))],
                    );
                }
            }
            Ok((inline, sinais, vencidas))
        })?;
        for sid in &sinais {
            self.sinalizar(&cont, sid);
        }
        if vencidas.is_empty() {
            escrever("continuidade: nenhuma sessão vencida.");
        }
        if seco {
            for sid in &vencidas {
                if let Err(f) = self.tratar(sid, cfg, true) {
                    self.erro_verificador(&f);
                }
            }
        }
        Ok(inline)
    }

    fn erro_verificador(&self, f: &Falha) {
        self.cont()
            .registrar_log("erro_verificador", &[("erro", json!(f.0))]);
    }

    /// Retomadas no próprio processo, em paralelo até o limite (sem trabalhador destacado).
    fn retomar_em_threads(&self, sids: &[String], cfg: &Map<String, Value>) {
        let fila = Mutex::new(sids.iter().cloned().collect::<VecDeque<String>>());
        let n = (inteiro(cfg, "max_retomadas_paralelas").max(1) as usize).min(sids.len());
        std::thread::scope(|escopo| {
            for _ in 0..n {
                escopo.spawn(|| loop {
                    let proxima = match fila.lock() {
                        Ok(mut f) => f.pop_front(),
                        Err(_) => None,
                    };
                    let Some(sid) = proxima else {
                        break;
                    };
                    self.retomar_com_trava(&sid, cfg);
                });
            }
        });
    }

    /// Trata uma sessão sob a trava dela; `false` se outra retomada já a segura.
    fn retomar_com_trava(&self, sid: &str, cfg: &Map<String, Value>) -> bool {
        let cont = self.cont();
        if cont.arquivo_sinal(sid).is_none() {
            return false;
        }
        let caminho = cont.dir().join(format!("retomar-{sid}.lock"));
        match travar(&caminho, Duration::ZERO) {
            Ok(_trava) => {
                let resultado = self.tratar(sid, cfg, false);
                self.soltar_pid(sid);
                if let Err(f) = resultado {
                    self.erro_verificador(&f);
                }
                true
            }
            Err(e) if e.kind() == io::ErrorKind::TimedOut => {
                cont.registrar_log("retomada_ja_em_curso", &[("sessao", json!(curto_s(sid)))]);
                false
            }
            Err(e) => {
                self.erro_verificador(&Falha::from(e));
                false
            }
        }
    }

    /// Apaga o PID deste processo da sessão: com reuso de PID, ocuparia uma vaga fantasma.
    fn soltar_pid(&self, sid: &str) {
        let eu = i64::from(std::process::id());
        let _ = self.cont().com_estado(true, |_, estado| {
            if let Some(Value::Object(s)) = objeto_mut(estado, "sessoes").get_mut(sid) {
                if pid_de(&Value::Object(s.clone())) == eu {
                    s.shift_remove("retomada_pid");
                }
            }
            Ok(())
        });
    }

    // -------------------------------------------------------- relatórios e sinais
    /// Guarda o relatório para a sessão `destino`; devolve o registro (`None` se vazio).
    #[allow(clippy::too_many_arguments)]
    fn enfileirar_relatorio(
        &self,
        cont: &Continuidade<'_>,
        estado: &mut Map<String, Value>,
        destino: &str,
        cwd: &Value,
        fork: Value,
        texto: &str,
        nome: Value,
    ) -> Option<Value> {
        let corpo = texto_relatorio(texto);
        if corpo.is_empty() {
            return None;
        }
        let momento = agora();
        let relatorios = lista_mut(estado, "relatorios");
        let id = format!(
            "{}-{}-{}",
            curto_s(destino),
            carimbo(momento),
            relatorios.len()
        );
        let registro = json!({
            "id": id,
            "em": escrever_iso(momento),
            "destino": destino,
            "nome": nome,
            "cwd": norm(cwd),
            "fork": fork,
            "texto": corpo,
            "entregue_em": null,
        });
        relatorios.push(registro.clone());
        cont.registrar_log(
            "relatorio_enfileirado",
            &[
                ("sessao", json!(curto_s(destino))),
                ("fork", curto(&fork)),
                ("id", json!(id)),
            ],
        );
        Some(registro)
    }

    /// Grava o sinal da sessão (fora da trava do estado: o gancho dela vai querê-la).
    fn sinalizar(&self, cont: &Continuidade<'_>, sid: &str) {
        let Some(arq) = cont.arquivo_sinal(sid) else {
            return;
        };
        let gravar = || -> io::Result<()> {
            if let Some(pasta) = arq.parent() {
                std::fs::create_dir_all(pasta)?;
            }
            std::fs::write(&arq, escrever_iso(agora()))
        };
        if let Err(e) = gravar() {
            cont.registrar_log(
                "sinal_falhou",
                &[
                    ("sessao", json!(curto_s(sid))),
                    ("erro", json!(nome_do_erro(&e))),
                ],
            );
        }
    }

    /// Sessões vivas com relatório esperando: a cada verificação o sinal é repetido.
    fn sessoes_a_sinalizar(
        &self,
        cont: &Continuidade<'_>,
        estado: &mut Map<String, Value>,
        cfg: &Map<String, Value>,
    ) -> Vec<String> {
        if !verdadeiro(cfg.get("acordar_sessao").unwrap_or(&Value::Null)) {
            return Vec::new();
        }
        let mut destinos: Vec<String> = lista_mut(estado, "relatorios")
            .iter()
            .filter_map(|r| {
                let destino = campo(r, "destino").as_str()?;
                cont.pode_acordar(r, destino, cfg)
                    .then(|| destino.to_string())
            })
            .collect();
        destinos.sort();
        destinos.dedup();
        destinos
            .into_iter()
            .filter(|d| cont.sessao_viva(d).is_some())
            .collect()
    }

    // -------------------------------------------------------- execuções
    /// Execuções em andamento que a retomada desta sessão precisa reencaminhar.
    fn execucoes_para_retomar(
        &self,
        cont: &Continuidade<'_>,
        s: &Map<String, Value>,
    ) -> Vec<Value> {
        if !cont.no_projeto(proj(s)) {
            return Vec::new();
        }
        let limite_v = s.get("limite").unwrap_or(&Value::Null);
        let janela_v = s.get("janela_execucoes_desde").unwrap_or(&Value::Null);
        let desde = de_iso(ou(janela_v, campo(limite_v, "detectado_em")));
        let candidatas = execucao::para_retomar(&self.c.execucao, desde);
        // O limite vale para a conta inteira: só entram as execuções desta sessão (ou da
        // original do fork) e, sem dono gravado, as que ninguém avançou depois do limite.
        let donas: Vec<&Value> = [s.get("sid"), s.get("origem")]
            .into_iter()
            .flatten()
            .filter(|v| verdadeiro(v))
            .collect();
        let limite = de_iso(campo(limite_v, "detectado_em"));
        let mut escolhidas = Vec::new();
        for e in candidatas {
            if !verdadeiro(campo(&e, "slug")) {
                continue;
            }
            let dona = campo(&e, "session_id");
            if verdadeiro(dona) {
                if donas.contains(&dona) {
                    escolhidas.push(e);
                }
                continue;
            }
            let mexida = de_iso(campo(&e, "atualizado_em"));
            let janela = de_iso(janela_v).or(limite);
            if let (Some(m), Some(j)) = (mexida, janela) {
                if m > j && !verdadeiro(campo(campo(&e, "retomada"), "em")) {
                    continue;
                }
            }
            escolhidas.push(e);
        }
        escolhidas
    }

    /// Das listadas que seguem `em_andamento`, as sem registro `retomada` desde `desde`.
    fn nao_encaminhadas(&self, slugs: &[String], desde: Option<i64>) -> Vec<String> {
        slugs
            .iter()
            .filter(|slug| {
                let Some(estado) = execucao::ler(&self.c.execucao, slug) else {
                    return false;
                };
                if estado.as_object().is_none_or(Map::is_empty) {
                    return false;
                }
                campo(&estado, "situacao").as_str() == Some("em_andamento")
                    && !execucao::encaminhada_desde(&estado, desde)
            })
            .cloned()
            .collect()
    }

    /// Confirmadas que não avançaram passo nem situação: sinal de subagente morto cedo.
    fn sem_avanco(&self, antes: &[(String, Value, Value)], desde: Option<i64>) -> Vec<String> {
        antes
            .iter()
            .filter(|(slug, passo, situacao)| {
                let estado = execucao::ler(&self.c.execucao, slug).unwrap_or_else(|| json!({}));
                execucao::encaminhada_desde(&estado, desde)
                    && campo(&estado, "passo_concluido") == passo
                    && campo(&estado, "situacao") == situacao
            })
            .map(|(slug, _, _)| slug.clone())
            .collect()
    }

    // -------------------------------------------------------- instrução
    /// Tarefa que parou, com a decisão e os subagentes.
    fn bloco_tarefa(&self, tarefa_id: &Value, fork: bool) -> String {
        let Some(id) = tarefa_id.as_str() else {
            return String::new();
        };
        if !roteador_nucleo::tarefas::valido(id) {
            return String::new();
        }
        let Some(tarefa) = tarefas::ler(&self.c.tarefas, id) else {
            return String::new();
        };
        if tarefa.as_object().is_none_or(Map::is_empty) {
            return String::new();
        }
        let dec = campo(&tarefa, "decisao");
        let skill = campo(dec, "skill");
        let mut linhas = vec![format!(
            "\n\nTarefa que parou: {} ({}); especialista `{}`, modelo `{}`{}.",
            texto_simples(campo(&tarefa, "id")),
            ou_texto(campo(&tarefa, "titulo"), "sem título"),
            ou_texto(campo(dec, "especialista"), "general-purpose"),
            ou_texto(campo(dec, "modelo"), "o mesmo"),
            if verdadeiro(skill) {
                format!(", skill `{}`", texto_simples(skill))
            } else {
                String::new()
            }
        )];
        let todos = campo(&tarefa, "subagentes")
            .as_array()
            .cloned()
            .unwrap_or_default();
        let subagentes: Vec<&Value> = todos[todos.len().saturating_sub(5)..]
            .iter()
            .filter(|x| verdadeiro(campo(x, "agent_id")))
            .collect();
        if !subagentes.is_empty() {
            let lista = subagentes
                .iter()
                .map(|x| {
                    format!(
                        "`{}` ({}, {}, {})",
                        texto_simples(campo(x, "agent_id")),
                        ou_texto(campo(x, "agent_type"), "?"),
                        ou_texto(campo(x, "modelo"), "?"),
                        ou_texto(campo(x, "estado"), "?")
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
            if fork {
                // Fork: os subagentes são da sessão original; SendMessage não os alcança daqui.
                linhas.push(format!(
                    "Subagentes da tarefa (na sessão original, não retomáveis daqui): {lista}. Se for \
                     delegar, abra um novo com o mesmo especialista e modelo e passe o contexto."
                ));
            } else {
                linhas.push(format!(
                    "Subagentes da tarefa: {lista}. Retome-os com SendMessage pelo agent_id antes de abrir outro."
                ));
            }
        }
        linhas.push(format!(
            "Repasse `tarefa: {}` a quem continuar o trabalho.",
            texto_simples(campo(&tarefa, "id"))
        ));
        linhas.join("\n")
    }

    /// Instrução explícita por execução pendente.
    fn bloco_execucoes(&self, execucoes: &[Value]) -> String {
        if execucoes.is_empty() {
            return String::new();
        }
        let mut grupos: Vec<(Value, Vec<&Value>)> = Vec::new();
        for e in execucoes {
            let chave = ou(campo(campo(e, "grupo"), "slug"), campo(e, "slug")).clone();
            match grupos.iter_mut().find(|(k, _)| *k == chave) {
                Some((_, itens)) => itens.push(e),
                None => grupos.push((chave, vec![e])),
            }
        }
        let mut linhas = Vec::new();
        for (_, itens) in &grupos {
            let grupo = campo(itens[0], "grupo");
            let sub = campo(itens[0], "subagente");
            let especialista = ou_texto(
                ou(campo(grupo, "especialista"), campo(sub, "tipo")),
                "o mesmo especialista",
            );
            let modelo = ou_texto(
                ou(campo(grupo, "modelo"), campo(sub, "modelo")),
                "o mesmo modelo",
            );
            let entregas = itens
                .iter()
                .map(|e| {
                    format!(
                        "`{}` (concluído `{}`, próximo `{}`, branch `{}`, pedido: {})",
                        texto_simples(campo(e, "slug")),
                        texto_simples(campo(e, "passo_concluido")),
                        texto_simples(campo(e, "proximo_passo")),
                        texto_simples(campo(e, "branch")),
                        resumo(&ou_texto(campo(e, "pedido"), ""), 160)
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
            linhas.push(format!(
                "- subagente `{especialista}` ({modelo}) para {entregas}"
            ));
        }
        let slugs = execucoes
            .iter()
            .map(|e| texto_simples(campo(e, "slug")))
            .collect::<Vec<_>>()
            .join(" ");
        let exec = self.c.comando_execucao();
        format!(
            "\n\nExecuções ponta a ponta paradas por este limite (estado em `{exec}`), cada uma exige um \
             subagente que continue:\n{}\n\
             Para cada linha: se o subagente original ainda existir nesta sessão, use SendMessage; senão \
             abra um novo com o especialista e o modelo indicados, EM PRIMEIRO PLANO \
             (run_in_background: false; vários na mesma mensagem rodam em paralelo), porque esta retomada \
             roda em `claude -p` e o que fica em segundo plano pode ser encerrado depois que o turno termina \
             (casos de 10/12 e 22/12, subagente interrompido no meio). No prompt do subagente passe o slug, o plano registrado, o \
             último passo concluído e a frase \"continue do próximo passo sem refazer push, merge ou deploy\", \
             e mande que a PRIMEIRA ação dele seja \
             `{exec} retomada <slug> --especialista \"<especialista>\" --modelo \
             <modelo> --sessao <id desta sessão>` para cada slug que conduzir, depois \
             `{exec} verificar <slug>` (sempre com este `--projeto`: sem ele, um worktree leria outro \
             estado). Esse registro é a prova de que a \
             instrução chegou: sem ele a continuidade considera a execução não encaminhada e tenta de novo. \
             Slugs: {slugs}.",
            linhas.join("\n")
        )
    }

    /// Como o relatório chega à sessão original.
    fn como_entregar(sid: &str, nome: Option<&str>) -> String {
        let apelido = nome
            .filter(|n| !n.is_empty())
            .map(|n| format!(" (\"{n}\")"))
            .unwrap_or_default();
        format!(
            "O relatório chega à sessão original {sid}{apelido} sozinho: o verificador guarda a SUA ÚLTIMA \
             RESPOSTA e acorda a original para mostrá-la ao dono. Por isso termine com o relatório final \
             completo (o que mudou, SHAs, runs de CI e deploy, beta, o que falta e o que o dono deve fazer), \
             começando por \"Resultado da retomada automática\". NÃO use SendMessage para a sessão original \
             (o Claude Code retém a mensagem e o relatório sairia duplicado)."
        )
    }

    /// Ponto com que retomar numa conversa limpa, em vez de reabrir a antiga. Só quando compensa:
    /// a conversa é grande, a pausa foi longa (o cache dela venceu e seria relido inteiro) e o
    /// relatório `parcial` deste pedido, gravado perto do limite, diz de onde continuar.
    fn ponto_para_retomada_limpa(
        &self,
        s: &Map<String, Value>,
        cfg: &Map<String, Value>,
    ) -> Option<String> {
        let limite = s.get("limite")?;
        let parou = de_iso(campo(limite, "detectado_em"))?;
        let pausa = agora() - parou;
        if !verdadeiro(cfg.get("retomada_limpa")?)
            || s.get("origem").is_some_and(verdadeiro)
            || pausa < minutos(cfg, "retomada_limpa_min") as i64
        {
            return None;
        }
        let (_, tokens) = economia::uso(Path::new(s.get("transcript")?.as_str()?))?;
        if (tokens as f64) < num(cfg, "retomada_limpa_tokens") {
            return None;
        }
        let tid = campo(limite, "tarefa_id").as_str()?;
        // Subagente parado no meio só é retomável pela conversa que o abriu.
        let tarefa = tarefas::ler(&self.c.tarefas, tid)?;
        let pela_metade = campo(&tarefa, "subagentes").as_array().is_some_and(|l| {
            l.iter()
                .any(|a| campo(a, "estado").as_str() != Some("completed"))
        });
        if pela_metade {
            return None;
        }
        // A sessão trabalhou depois da parada, chamada pelo roteador: o ponto não contém isso.
        if turnos_de_recado(s).iter().any(|(de, _)| *de > parou) {
            return None;
        }
        // Deste pedido e do momento da parada: o trabalho posterior ao ponto não estaria nele.
        let desde = de_iso(s.get("pedido_em")?)?.max(parou - PONTO_ANTES_DO_LIMITE_S);
        // E posterior à última mensagem, mesmo curta ("não mexa no banco"): ela pode mudar o pedido.
        // Sem esse horário (estado de versão anterior), não há como saber: reabre a conversa.
        let desde = desde.max(de_iso(s.get("mensagem_em")?)? + 1);
        let ponto = relatorio::ponto_salvo(self.c, tid, desde)?;
        Some(fatiar(&ponto.corpo, LIMITE_RELATORIO).to_string())
    }

    /// Mensagem da retomada em conversa limpa: o ponto salvo substitui o histórico.
    fn instrucao_limpa(
        &self,
        sid: &str,
        s: &Map<String, Value>,
        nome: Option<&str>,
        execucoes: &[Value],
        ponto: &str,
    ) -> String {
        let limite = s.get("limite").unwrap_or(&Value::Null);
        let conversa = s
            .get("transcript")
            .filter(|v| verdadeiro(v))
            .map(|t| format!(" A conversa antiga está em {}: consulte só o trecho que faltar, sem lê-la inteira.", texto_simples(t)))
            .unwrap_or_default();
        format!(
            "{MARCA} Retomada automática em conversa limpa: a sessão {sid} parou em {} por {} e o horário de \
             retomada chegou. Você não tem o histórico dela; o ponto salvo está abaixo.{conversa} Pedido do \
             usuário: \"{}\". Antes de agir, confira o estado real (git status, arquivos e tarefas) e continue \
             pelas pendências, sem refazer o que já foi concluído. {}{}{}\n\nPonto salvo da tarefa:\n{ponto}",
            hora_local(de_iso(campo(limite, "detectado_em"))),
            ou_texto(campo(limite, "erro"), "limite"),
            ou_texto(s.get("pedido").unwrap_or(&Value::Null), "não registrado; veja o ponto salvo"),
            Self::como_entregar(sid, nome),
            self.bloco_tarefa(campo(limite, "tarefa_id"), true),
            self.bloco_execucoes(execucoes),
        )
    }

    /// Mensagem da retomada. Com `origem`, a retomada roda em fork da sessão `origem`, viva.
    fn instrucao(
        &self,
        s: &Map<String, Value>,
        cfg: &Map<String, Value>,
        origem: Option<&str>,
        nome: Option<&str>,
        execucoes: &[Value],
    ) -> String {
        let limite = s.get("limite").unwrap_or(&Value::Null);
        let bloco = self.bloco_tarefa(campo(limite, "tarefa_id"), origem.is_some())
            + &self.bloco_execucoes(execucoes);
        let erro = match limite.as_object().and_then(|m| m.get("erro")) {
            Some(v) => texto_simples(v),
            None => "limite".into(),
        };
        let tentativas = s
            .get("tentativas")
            .map(texto_simples)
            .unwrap_or_else(|| "0".into());
        let texto = format!(
            "{MARCA} Retomada automática: esta sessão parou por {erro} em {} e o horário de retomada chegou \
             (tentativa {tentativas} de {}). Continue a tarefa pendente de onde parou, sem refazer o que já \
             foi concluído. Último pedido do usuário: \"{}\". Antes de agir, confira o estado real \
             (git status, arquivos, tarefas e subagentes). ",
            hora_local(de_iso(campo(limite, "detectado_em"))),
            texto_cfg(cfg, "max_tentativas"),
            ou_texto(
                s.get("pedido").unwrap_or(&Value::Null),
                "não registrado; use o histórico desta conversa"
            ),
        );
        let Some(origem) = origem else {
            // Sessão nascida de um fork (nova tentativa no lugar): o dono segue na original.
            let pai = s.get("origem").filter(|v| verdadeiro(v));
            let entrega = match pai {
                Some(p) => {
                    let nome_pai = s
                        .get("origem_nome")
                        .filter(|v| verdadeiro(v))
                        .map(texto_simples);
                    format!(
                        " {}",
                        Self::como_entregar(&texto_simples(p), nome_pai.as_deref())
                    )
                }
                None => String::new(),
            };
            return format!(
                "{texto}Subagentes parados por limite devem ser retomados com SendMessage. \
                 Ao terminar, entregue o relatório final normalmente.{entrega}{bloco}"
            );
        };
        // Fork: o dono acompanha a sessão original, não esta.
        let apelido = nome
            .filter(|n| !n.is_empty())
            .map(|n| format!(" (nome \"{n}\")"))
            .unwrap_or_default();
        let subagentes = s
            .get("transcript")
            .filter(|v| verdadeiro(v))
            .map(|t| {
                PathBuf::from(texto_simples(t))
                    .with_extension("")
                    .join("subagents")
            })
            .map(|p| format!(" (o transcript deles fica em {})", p.display()))
            .unwrap_or_default();
        format!(
            "{texto}Esta é uma sessão nova (fork) da sessão {origem}{apelido}, que segue aberta e é onde o dono \
             acompanha o trabalho. Os subagentes abertos lá não são retomáveis daqui com SendMessage: \
             abra um novo com o mesmo especialista e modelo, em primeiro plano (run_in_background: false), \
             e passe o contexto{subagentes}. {}{bloco}",
            Self::como_entregar(origem, nome)
        )
    }

    // -------------------------------------------------------- retomada
    /// Roda o `claude -p --resume` da sessão; o resultado é um objeto com `ok`, `motivo` e afins.
    fn executar_retomada(
        &self,
        sid: &str,
        p: &Preparo,
        cfg: &Map<String, Value>,
    ) -> Map<String, Value> {
        let (s, execucoes, fork) = (&p.copia, &p.execucoes, p.fork);
        let ponto = p.ponto.as_deref();
        let nome = (!p.nome.is_empty()).then_some(p.nome.as_str());
        let falha = |motivo: String| {
            let mut m = Map::new();
            m.insert("ok".into(), json!(false));
            m.insert("motivo".into(), json!(motivo));
            m
        };
        let Some(claude) = localizar_claude(cfg) else {
            return falha("claude_nao_encontrado".into());
        };
        if cfg!(windows) {
            let ext = Path::new(&claude)
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_lowercase);
            if matches!(ext.as_deref(), Some("cmd" | "bat")) {
                return falha("claude_cmd_nao_suportado".into());
            }
        }
        let mut comando = vec![claude, "-p".into()];
        if ponto.is_none() {
            comando.extend(["--resume".into(), sid.into()]);
        }
        comando.extend(["--output-format".into(), "json".into()]);
        if fork && ponto.is_none() {
            comando.push("--fork-session".into());
        }
        let permissao = cfg.get("permissao").unwrap_or(&Value::Null);
        if verdadeiro(permissao) {
            comando.push("--permission-mode".into());
            comando.push(texto_simples(permissao));
        }
        comando.push(match ponto {
            Some(p) => self.instrucao_limpa(sid, s, nome, execucoes, p),
            None => self.instrucao(s, cfg, fork.then_some(sid), nome, execucoes),
        });
        let mut ambiente: Vec<(String, String)> = vec![
            (ENV_ORIGEM.into(), sid.into()),
            (
                "CLAUDE_PROJECT_DIR".into(),
                self.c.projeto.to_string_lossy().into_owned(),
            ),
        ];
        // A instrução pede primeiro plano, mas nem sempre é seguida: a espera vai até pouco
        // antes do prazo da retomada, para o subagente terminar e o relatório sair.
        let timeout_min = num(cfg, "timeout_retomada_min");
        let espera = MARGEM_ESPERA_MIN.max(timeout_min - MARGEM_ESPERA_MIN);
        ambiente.push((
            ENV_ESPERA_SEGUNDO_PLANO.into(),
            ((espera * 60_000.0).trunc() as i64).to_string(),
        ));
        let cwd = proj(s).as_str().filter(|c| !c.is_empty()).map(Path::new);
        let prazo = Duration::from_secs_f64((timeout_min * 60.0).max(0.0));
        let saida = match self.executor.executar(&comando, cwd, &ambiente, prazo) {
            Ok(s) => s,
            Err(FalhaExecucao::Prazo) => return falha("timeout".into()),
            Err(FalhaExecucao::Inicio(nome)) => return falha(format!("erro_ao_iniciar:{nome}")),
        };
        let stdout = String::from_utf8_lossy(&saida.stdout).into_owned();
        let mut dado = Map::new();
        for linha in splitlines(strip(&stdout)).into_iter().rev() {
            if let Ok(v) = serde_json::from_str::<Value>(linha) {
                if let Value::Object(m) = v {
                    dado = m;
                }
                break;
            }
        }
        let resultado = dado.get("result").unwrap_or(&Value::Null);
        let mut texto = if verdadeiro(resultado) {
            texto_simples(resultado)
        } else {
            String::new()
        };
        if texto.is_empty() {
            texto = final_de(&String::from_utf8_lossy(&saida.stderr), 2000).to_string();
        }
        let ok = saida.codigo == 0
            && !dado.is_empty()
            && !verdadeiro(dado.get("is_error").unwrap_or(&Value::Null));
        let limite = !ok
            && regex::Regex::new(r"(?i)\b(?:limit|rate.?limit|429|quota|overloaded|529)\b")
                .is_ok_and(|re| re.is_match(&texto));
        let mut m = Map::new();
        m.insert("ok".into(), json!(ok));
        m.insert("codigo".into(), json!(saida.codigo));
        m.insert(
            "subtype".into(),
            dado.get("subtype").cloned().unwrap_or(Value::Null),
        );
        m.insert(
            "sessao".into(),
            dado.get("session_id").cloned().unwrap_or(Value::Null),
        );
        m.insert("texto".into(), json!(texto));
        m.insert("limite".into(), json!(limite));
        m
    }

    /// Primeira fase (sob a trava): decide abandonar, esperar ou retomar; prepara a retomada.
    fn preparar(
        &self,
        cont: &mut Continuidade<'_>,
        estado: &mut Map<String, Value>,
        sid: &str,
        cfg: &Map<String, Value>,
        seco: bool,
    ) -> Option<Preparo> {
        let mut s = match objeto_mut(estado, "sessoes").get(sid) {
            Some(Value::Object(m)) if !m.is_empty() => m.clone(),
            _ => return None,
        };
        if s.get("situacao").and_then(Value::as_str) != Some("limite") {
            return None;
        }
        let momento = agora();
        lista_mut(&mut s, "historico");
        let limite = s.get("limite").cloned().unwrap_or(Value::Null);
        let detectado = de_iso(campo(&limite, "detectado_em")).unwrap_or(momento);
        let primeira =
            de_iso(s.get("primeira_deteccao").unwrap_or(&Value::Null)).unwrap_or(detectado);
        let reset = de_iso(campo(&limite, "reset_em"));
        // O teto conta a partir da reabertura: um limite semanal reabre dias depois. O último
        // reset fica guardado para um limite seguinte que venha sem horário.
        if let Some(r) = reset {
            s.insert("ultimo_reset".into(), iso(Some(r)));
        }
        let ultimo_reset = de_iso(s.get("ultimo_reset").unwrap_or(&Value::Null));
        let base = primeira.max(ultimo_reset.unwrap_or(primeira));
        let teto = base + (num(cfg, "teto_horas") * 3600.0) as i64;
        let tentativas = s.get("tentativas").and_then(numero).unwrap_or(0.0);
        let pasta = proj(&s)
            .as_str()
            .filter(|p| !p.is_empty())
            .map(PathBuf::from);
        let motivo = if tentativas >= num(cfg, "max_tentativas") {
            Some(format!(
                "{} tentativas sem sucesso",
                texto_simples(s.get("tentativas").unwrap_or(&Value::Null))
            ))
        } else if momento > teto {
            Some(format!(
                "limite além do teto de {}h{}",
                texto_cfg(cfg, "teto_horas"),
                reset
                    .map(|r| format!(" (reset {})", hora_local(Some(r))))
                    .unwrap_or_default()
            ))
        } else if !pasta.as_ref().is_some_and(|p| p.is_dir()) {
            Some("diretório da sessão não existe mais".to_string())
        } else {
            None
        };
        let gravar_s = |estado: &mut Map<String, Value>, s: &Map<String, Value>| {
            objeto_mut(estado, "sessoes").insert(sid.to_string(), Value::Object(s.clone()));
        };
        if let Some(motivo) = motivo {
            escrever(&format!(
                "continuidade: {} -> abandonar ({motivo})",
                curto_s(sid)
            ));
            if !seco {
                s.insert("situacao".into(), json!("abandonada"));
                lista_mut(&mut s, "historico")
                    .push(json!({"em": agora_iso(), "evento": "abandonada", "motivo": motivo}));
                let texto = format!(
                    "desisti de retomar a sessão {}: {motivo}. Retome à mão (`claude --resume {sid}`). Pedido: {}",
                    curto_s(sid),
                    ou_texto(s.get("pedido").unwrap_or(&Value::Null), "?")
                );
                gravar_s(estado, &s);
                let cwd = proj(&s).clone();
                cont.avisar(estado, cfg, &cwd, texto, true);
            }
            return None;
        }
        // Alguém já continuou (usuário, auto-continue nativo): há conversa nova no transcript.
        // A fala da sessão sobre um recado, ou numa retomada que morreu no meio, não conta.
        if transcript_avancou(
            s.get("transcript").unwrap_or(&Value::Null),
            detectado + 120,
            &turnos_de_recado(&s),
        ) {
            escrever(&format!(
                "continuidade: {} -> já continuada por outro meio",
                curto_s(sid)
            ));
            if !seco {
                s.insert("situacao".into(), json!("retomada_por_outro"));
                lista_mut(&mut s, "historico")
                    .push(json!({"em": agora_iso(), "evento": "retomada_por_outro"}));
                cont.registrar_log("retomada_por_outro", &[("sessao", json!(curto_s(sid)))]);
                gravar_s(estado, &s);
            }
            return None;
        }
        let viva = cont.sessao_viva(sid);
        // `cli`/desktop têm o auto-continue nativo; `sdk-*` (Remote Control, -p) não.
        let interativa = viva
            .as_ref()
            .is_some_and(|v| !ou_texto(campo(v, "entrypoint"), "").starts_with("sdk"));
        if interativa && !verdadeiro(s.get("carencia_aplicada").unwrap_or(&Value::Null)) {
            escrever(&format!(
                "continuidade: {} -> sessão interativa viva; carência",
                curto_s(sid)
            ));
            if !seco {
                s.insert("carencia_aplicada".into(), json!(true));
                s.insert(
                    "proxima_verificacao".into(),
                    iso(Some(momento + minutos(cfg, "carencia_nativa_min") as i64)),
                );
                gravar_s(estado, &s);
            }
            return None;
        }
        let fork = viva.is_some();
        // A sessão original viva é a única que alcança os próprios subagentes: primeiro ela é
        // acordada para continuar; o fork fica para quando ela não responder.
        if fork
            && verdadeiro(cfg.get("acordar_sessao").unwrap_or(&Value::Null))
            && campo(&limite, "chamada_em").is_null()
        {
            escrever(&format!(
                "continuidade: {} -> acordar a sessão original",
                curto_s(sid)
            ));
            if !seco {
                if let Some(l) = s.get_mut("limite").and_then(Value::as_object_mut) {
                    l.insert("chamada_em".into(), agora_iso());
                }
                let tentativas = mais_um(s.get("tentativas"));
                s.insert("tentativas".into(), tentativas);
                s.insert(
                    "proxima_verificacao".into(),
                    iso(Some(momento + ESPERA_DA_ORIGINAL_S)),
                );
                lista_mut(&mut s, "historico")
                    .push(json!({"em": agora_iso(), "evento": "original_chamada"}));
                gravar_s(estado, &s);
                let execucoes = self.execucoes_para_retomar(cont, &s);
                let bloco = if execucoes.is_empty() {
                    String::new()
                } else {
                    self.bloco_execucoes(&execucoes)
                };
                cont.pedir_continuacao(estado, sid, &s, &bloco);
                cont.registrar_log("original_chamada", &[("sessao", json!(curto_s(sid)))]);
            }
            return None;
        }
        // Nunca dois agentes no mesmo worktree: espera quem já está trabalhando.
        if let Some(a) = cont.ocupante_da_retomada(estado, sid, &s) {
            escrever(&format!(
                "continuidade: {} -> espera ({} ativo no worktree)",
                curto_s(sid),
                a.id
            ));
            if !seco {
                s.insert(
                    "proxima_verificacao".into(),
                    iso(Some(momento + minutos(cfg, "intervalo_min") as i64)),
                );
                gravar_s(estado, &s);
                cont.registrar_log(
                    "retomada_espera_worktree",
                    &[("sessao", json!(curto_s(sid))), ("agente", json!(a.id))],
                );
            }
            return None;
        }
        let ponto = self.ponto_para_retomada_limpa(&s, cfg);
        // Conversa limpa também é outra sessão: o relatório volta para a original.
        let fork = fork || ponto.is_some();
        escrever(&format!(
            "continuidade: {} -> retomar ({})",
            curto_s(sid),
            match (&ponto, fork) {
                (Some(_), _) => "conversa limpa",
                (None, true) => "fork",
                (None, false) => "no lugar",
            }
        ));
        if seco {
            return None;
        }
        s.insert("situacao".into(), json!("retomando"));
        let tentativas = mais_um(s.get("tentativas"));
        s.insert("tentativas".into(), tentativas.clone());
        s.insert("retomada_iniciada_em".into(), agora_iso());
        s.insert("retomada_pid".into(), json!(std::process::id()));
        s.insert("retomada_fork".into(), json!(fork));
        // Vira `true` quando o relatório entra na fila; até lá, um trabalhador morto não deixou nada.
        s.insert("retomada_relatorio".into(), json!(false));
        s.shift_remove("retomada_causa");
        lista_mut(&mut s, "historico")
            .push(json!({"em": agora_iso(), "evento": "retomando", "fork": fork, "limpa": ponto.is_some()}));
        let aviso = format!(
            "retomada automática da sessão {} iniciada ({}; tentativa {}/{}).",
            curto_s(sid),
            if ponto.is_some() {
                "em conversa limpa, a partir do ponto salvo"
            } else if fork {
                "em sessão nova, a original segue aberta"
            } else {
                "na própria sessão"
            },
            texto_simples(&tentativas),
            texto_cfg(cfg, "max_tentativas")
        );
        let nome = viva
            .as_ref()
            .map(|v| fatiar(&ou_texto(campo(v, "name"), ""), 80).to_string())
            .unwrap_or_default();
        if !nome.is_empty() {
            // A sessão do fork herda (ao_evento) para endereçar o relatório.
            s.insert("nome".into(), json!(nome));
        }
        gravar_s(estado, &s);
        let cwd = proj(&s).clone();
        if fork {
            cont.avisar_inicio(estado, sid, &cwd, &aviso);
        }
        cont.avisar(estado, cfg, &cwd, aviso, true);
        let execucoes = self.execucoes_para_retomar(cont, &s);
        let enviar: Vec<String> = execucoes
            .iter()
            .filter(|e| verdadeiro(campo(e, "slug")))
            .map(|e| texto_simples(campo(e, "slug")))
            .collect();
        let mut antes: Vec<(String, Value, Value)> = Vec::new();
        for e in execucoes.iter().filter(|e| verdadeiro(campo(e, "slug"))) {
            let slug = texto_simples(campo(e, "slug"));
            let par = (
                slug.clone(),
                campo(e, "passo_concluido").clone(),
                campo(e, "situacao").clone(),
            );
            match antes.iter_mut().find(|(k, _, _)| *k == slug) {
                Some(item) => *item = par,
                None => antes.push(par),
            }
        }
        let inicio = de_iso(s.get("retomada_iniciada_em").unwrap_or(&Value::Null));
        Some(Preparo {
            copia: s,
            execucoes,
            fork,
            ponto,
            nome,
            enviar,
            antes,
            inicio,
        })
    }

    /// Uma sessão: decide, retoma com o `claude -p` (fora da trava) e registra o resultado.
    fn tratar(&self, sid: &str, cfg: &Map<String, Value>, seco: bool) -> Result<(), Falha> {
        let pasta = self.cont().com_estado(false, |_, estado| {
            Ok(estado
                .get("sessoes")
                .and_then(|todas| todas.get(sid))
                .and_then(Value::as_object)
                .and_then(|s| proj(s).as_str())
                .map(PathBuf::from))
        })?;
        match pasta.and_then(|p| self.c.da_sessao(&p)) {
            Some(c) => Verificador::novo(&c, self.executor).tratar_no_projeto(sid, cfg, seco),
            None => self.tratar_no_projeto(sid, cfg, seco),
        }
    }

    fn tratar_no_projeto(
        &self,
        sid: &str,
        cfg: &Map<String, Value>,
        seco: bool,
    ) -> Result<(), Falha> {
        let mut cont = self.cont();
        let preparo = cont.com_estado(!seco, |cont, estado| {
            let preparo = self.preparar(cont, estado, sid, cfg, seco);
            Ok((preparo, cont.destinos_de_recados(estado, cfg)))
        })?;
        let (preparo, destinos) = preparo;
        // Aviso de início ou pedido de continuação: a sessão original sabe na hora.
        if !seco && destinos.iter().any(|d| d == sid) {
            self.sinalizar(&cont, sid);
        }
        let Some(p) = preparo else {
            return Ok(());
        };
        let mut resultado = self.executar_retomada(sid, &p, cfg);
        // Retomada "ok" sem que cada execução listada confirme o recebimento da instrução
        // (registro `retomada` da execução) não conta como encaminhada.
        let ok_bruto = verdadeiro(resultado.get("ok").unwrap_or(&Value::Null));
        let faltam = if ok_bruto {
            self.nao_encaminhadas(&p.enviar, p.inicio)
        } else {
            Vec::new()
        };
        if !faltam.is_empty() {
            resultado.insert("ok".into(), json!(false));
            resultado.insert("motivo".into(), json!("execucoes_nao_encaminhadas"));
            resultado.insert("nao_encaminhadas".into(), json!(faltam));
        }
        let ok = verdadeiro(resultado.get("ok").unwrap_or(&Value::Null));
        let parados = if ok {
            self.sem_avanco(&p.antes, p.inicio)
        } else {
            Vec::new()
        };
        // Fork (ou nova tentativa no lugar de uma sessão nascida de fork): o dono está na
        // sessão original, então a resposta final vai para a fila dela.
        let entregar_a: Option<String> = if p.fork {
            Some(sid.to_string())
        } else {
            p.copia
                .get("origem")
                .filter(|v| verdadeiro(v))
                .map(texto_simples)
        };
        let r = |k: &str| resultado.get(k).cloned().unwrap_or(Value::Null);
        let relatorio_final = r("subtype").as_str() == Some("success") && verdadeiro(&r("texto"));
        let texto_completo = ou_texto(&r("texto"), "");

        let guardado = cont.com_estado(true, |cont, estado| {
            let mut s = match objeto_mut(estado, "sessoes").get(sid) {
                Some(Value::Object(m)) if !m.is_empty() => m.clone(),
                _ => p.copia.clone(),
            };
            objeto_mut(estado, "sessoes").insert(sid.to_string(), Value::Object(s.clone()));
            let destino_sid = r("sessao");
            let destino_chave = destino_sid
                .as_str()
                .filter(|d| !d.is_empty() && *d != sid)
                .map(str::to_string);
            let mut destino: Option<Map<String, Value>> = destino_chave.as_ref().and_then(|d| {
                objeto_mut(estado, "sessoes")
                    .get(d)
                    .and_then(Value::as_object)
                    .cloned()
            });
            let texto = resumo(&texto_completo, 300);
            lista_mut(&mut s, "historico").push(json!({
                "em": agora_iso(),
                "evento": if ok { "retomada_ok" } else { "retomada_falhou" },
                "codigo": r("codigo"),
                "subtype": r("subtype"),
                "motivo": r("motivo"),
                "sessao": curto(&destino_sid),
            }));
            cont.registrar_log(
                "retomada",
                &[
                    ("sessao", json!(curto_s(sid))),
                    ("ok", json!(ok)),
                    ("codigo", r("codigo")),
                    ("subtype", r("subtype")),
                    ("motivo", r("motivo")),
                    ("limite", r("limite")),
                    ("destino", curto(&destino_sid)),
                ],
            );
            // Só limite de novo (ou timeout) volta para a fila; outra falha para e mostra o
            // motivo real.
            let retomavel = verdadeiro(&r("limite")) || r("motivo").as_str() == Some("timeout");
            if !faltam.is_empty() {
                cont.registrar_log(
                    "execucoes_nao_encaminhadas",
                    &[("sessao", json!(curto_s(sid))), ("slugs", json!(faltam))],
                );
            }
            let mut guardado = None;
            if let (Some(alvo), true) = (&entregar_a, relatorio_final) {
                let pai = if alvo == sid {
                    s.clone()
                } else {
                    objeto_mut(estado, "sessoes")
                        .get(alvo)
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default()
                };
                let cwd = ou(proj(&pai), proj(&s)).clone();
                let fork_v = if verdadeiro(&destino_sid) {
                    destino_sid.clone()
                } else if !p.fork {
                    json!(sid)
                } else {
                    Value::Null
                };
                let nome_v = ou(
                    pai.get("nome").unwrap_or(&Value::Null),
                    p.copia.get("origem_nome").unwrap_or(&Value::Null),
                )
                .clone();
                guardado = self.enfileirar_relatorio(
                    cont,
                    estado,
                    alvo,
                    &cwd,
                    fork_v,
                    &texto_completo,
                    nome_v,
                );
            }
            let causa = if verdadeiro(&r("limite")) {
                "limite de uso de novo".to_string()
            } else if ok {
                "terminou sem texto".to_string()
            } else if verdadeiro(&r("motivo")) {
                texto_simples(&r("motivo"))
            } else if verdadeiro(&r("subtype")) {
                texto_simples(&r("subtype"))
            } else {
                format!("código {}", texto_simples(&r("codigo")))
            };
            if let Some(alvo) = &entregar_a {
                let original = if alvo == sid {
                    Some(&mut s)
                } else {
                    objeto_mut(estado, "sessoes")
                        .get_mut(alvo)
                        .and_then(Value::as_object_mut)
                };
                if let Some(m) = original {
                    if guardado.is_some() {
                        m.insert("retomada_relatorio".into(), json!(true));
                    } else {
                        m.insert("retomada_causa".into(), json!(causa));
                    }
                }
            }
            let situacao = |m: &Map<String, Value>| {
                m.get("situacao")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            };
            if let Some(d) = destino.as_mut() {
                // Fork: a sessão nova carrega a tarefa (os ganchos dela já registraram).
                s.insert("situacao".into(), json!("continuada"));
                s.insert("continuada_em".into(), destino_sid.clone());
                let sit_d = situacao(d);
                if !faltam.is_empty()
                    && matches!(sit_d.as_str(), "retomando" | "em_andamento" | "concluida")
                {
                    let limite_s = s
                        .get("limite")
                        .filter(|v| verdadeiro(v))
                        .cloned()
                        .unwrap_or_else(|| json!({}));
                    d.insert("limite".into(), limite_s);
                    let pd = ou(
                        d.get("primeira_deteccao").unwrap_or(&Value::Null),
                        s.get("primeira_deteccao").unwrap_or(&Value::Null),
                    )
                    .clone();
                    d.insert("primeira_deteccao".into(), pd);
                    let janela = s
                        .get("janela_execucoes_desde")
                        .cloned()
                        .unwrap_or(Value::Null);
                    reagendar_encaminhamento(d, cfg, &janela);
                } else if !ok && matches!(sit_d.as_str(), "retomando" | "em_andamento") {
                    apos_falha(cont, d, cfg, &texto, retomavel);
                }
            } else {
                let sit = situacao(&s);
                if !faltam.is_empty()
                    && matches!(sit.as_str(), "retomando" | "em_andamento" | "concluida")
                {
                    reagendar_encaminhamento(&mut s, cfg, &Value::Null);
                } else if !ok && matches!(sit.as_str(), "retomando" | "em_andamento" | "concluida")
                {
                    apos_falha(cont, &mut s, cfg, &texto, retomavel);
                } else if ok && sit == "retomando" {
                    s.insert("situacao".into(), json!("concluida"));
                }
            }
            // Este processo ainda vive, mas a retomada acabou: ela não conta mais como em curso.
            s.shift_remove("retomada_pid");
            objeto_mut(estado, "sessoes").insert(sid.to_string(), Value::Object(s.clone()));
            if let (Some(chave), Some(d)) = (&destino_chave, &destino) {
                objeto_mut(estado, "sessoes").insert(chave.clone(), Value::Object(d.clone()));
            }
            // `destino or s`: um destino vazio conta como ausente.
            let alvo: &Map<String, Value> = match &destino {
                Some(d) if !d.is_empty() => d,
                _ => &s,
            };
            let hora_alvo = || hora_local(de_iso(alvo.get("proxima_verificacao").unwrap_or(&Value::Null)));
            let entregar_curto = entregar_a.as_deref().map(curto_s).unwrap_or_else(|| "?".into());
            let msg = if !faltam.is_empty() {
                let mut msg = format!(
                    "retomada da sessão {} terminou, mas NÃO encaminhou a subagente as execuções \
                     {} (sem registro `retomada` na execução); {}",
                    curto_s(sid),
                    faltam.join(", "),
                    if situacao(alvo) == "limite" {
                        format!("nova tentativa ~{}.", hora_alvo())
                    } else {
                        "sem nova tentativa automática; retome à mão.".to_string()
                    }
                );
                if guardado.is_some() {
                    msg += &format!(
                        " O relatório do que foi feito vai para a sessão {entregar_curto}, que é acordada \
                         para mostrá-lo (ou o mostra na próxima mensagem do dono)."
                    );
                }
                msg
            } else if ok {
                let mut msg = format!(
                    "retomada automática da sessão {} terminou às {}",
                    curto_s(sid),
                    hora_local(Some(agora()))
                );
                if destino.is_some() {
                    let d = texto_simples(&destino_sid);
                    msg += &format!(" na sessão {d} (`claude --resume {d}` para ver)");
                }
                if guardado.is_some() {
                    msg += &format!(
                        ". O relatório completo foi guardado para a sessão {entregar_curto}, que é acordada \
                         para mostrá-lo (ou o mostra na próxima mensagem do dono)"
                    );
                }
                msg += &format!(
                    ". Resumo: {}",
                    if texto.is_empty() { "(sem texto)" } else { &texto }
                );
                if !parados.is_empty() {
                    msg += &format!(
                        " ATENÇÃO: {} confirmaram a instrução mas não avançaram nenhum \
                         passo; confira se o subagente seguiu até o fim.",
                        parados.join(", ")
                    );
                }
                msg
            } else if situacao(alvo) == "limite" {
                format!(
                    "retomada da sessão {} esbarrou no limite de novo; próxima tentativa ~{}.",
                    curto_s(sid),
                    hora_alvo()
                )
            } else {
                format!(
                    "retomada da sessão {} falhou ({causa}): {texto}. Sem nova tentativa \
                     automática; retome à mão (`claude --resume {sid}`).",
                    curto_s(sid)
                )
            };
            let cwd = proj(&s).clone();
            cont.avisar(estado, cfg, &cwd, msg, true);
            let mut chamar = guardado.is_some();
            if let Some(alvo) = &entregar_a {
                cont.avisar_fim(estado, alvo, &texto_simples(&cwd));
                chamar |= cont.destinos_de_recados(estado, cfg).contains(alvo);
            }
            Ok(chamar)
        })?;
        let acordar = verdadeiro(cfg.get("acordar_sessao").unwrap_or(&Value::Null));
        if let (true, true, Some(alvo)) = (guardado, acordar, &entregar_a) {
            self.sinalizar(&cont, alvo);
        }
        Ok(())
    }
}

/// Falha da retomada: limite/timeout volta para a fila; outra causa para de vez.
fn apos_falha(
    cont: &Continuidade<'_>,
    s: &mut Map<String, Value>,
    cfg: &Map<String, Value>,
    texto: &str,
    retomavel: bool,
) {
    if retomavel {
        voltar_para_limite(cont, s, cfg, texto);
    } else {
        s.insert("situacao".into(), json!("falha"));
        lista_mut(s, "historico")
            .push(json!({"em": agora_iso(), "evento": "falha", "erro": "retomada"}));
    }
}

/// Volta para a fila sem abrir janela nova: só as execuções não confirmadas são reenviadas.
///
/// A janela das execuções fica em `janela_execucoes_desde`; `limite.detectado_em` passa a
/// ser agora, senão a própria retomada que acabou de rodar conta como "transcript avançou".
fn reagendar_encaminhamento(s: &mut Map<String, Value>, cfg: &Map<String, Value>, janela: &Value) {
    let mut limite = s
        .get("limite")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let nova_janela = ou(
        ou(
            janela,
            s.get("janela_execucoes_desde").unwrap_or(&Value::Null),
        ),
        limite.get("detectado_em").unwrap_or(&Value::Null),
    )
    .clone();
    s.insert("janela_execucoes_desde".into(), nova_janela);
    limite.insert("detectado_em".into(), agora_iso());
    s.insert("limite".into(), Value::Object(limite));
    s.insert("situacao".into(), json!("limite"));
    lista_mut(s, "historico")
        .push(json!({"em": agora_iso(), "evento": "execucoes_nao_encaminhadas"}));
    s.insert(
        "proxima_verificacao".into(),
        iso(Some(agora() + minutos(cfg, "intervalo_min") as i64)),
    );
}

fn voltar_para_limite(
    cont: &Continuidade<'_>,
    s: &mut Map<String, Value>,
    cfg: &Map<String, Value>,
    texto: &str,
) {
    s.insert("situacao".into(), json!("limite"));
    // Limite/timeout de novo: reenvia a todas.
    s.shift_remove("janela_execucoes_desde");
    let mut limite = s
        .get("limite")
        .and_then(Value::as_object)
        .filter(|m| !m.is_empty())
        .cloned()
        .unwrap_or_default();
    let momento = agora();
    let novo_reset = reset_do_texto(texto, momento);
    limite.insert("detectado_em".into(), iso(Some(momento)));
    limite.insert("reset_em".into(), iso(novo_reset));
    limite.insert(
        "fonte_reset".into(),
        if novo_reset.is_some() {
            json!("texto")
        } else {
            Value::Null
        },
    );
    s.insert("limite".into(), Value::Object(limite));
    let proxima = cont.calcular_proxima(s, cfg);
    s.insert("proxima_verificacao".into(), iso(Some(proxima)));
}

/// `verificar [--seco] [--sessao <sid>]`.
pub fn comando(c: &Caminhos, args: &[String], desligado: bool) -> i32 {
    if desligado {
        eprintln!("roteador: desligado (kill switch); nada verificado");
        return 0;
    }
    let executor = ExecutorReal;
    let v = Verificador::novo(c, &executor);
    if let Some(i) = args.iter().position(|a| a == "--sessao") {
        let Some(sid) = args.get(i + 1) else {
            eprintln!("uso: roteador verificar --sessao <sid>");
            return 2;
        };
        return v.retomar(sid);
    }
    let seco = args.iter().any(|a| a == "--seco");
    let codigo = match v.verificar(seco) {
        Ok(codigo) => codigo,
        Err(f) => {
            v.erro_verificador(&f);
            1
        }
    };
    if !seco {
        crate::atualizar::agendada(c);
    }
    codigo
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod testes {
    use super::*;
    use crate::caminhos::exibir;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Executor falso: devolve a resposta configurada e conta as chamadas.
    struct Falso {
        resposta: Result<(i64, String), FalhaExecucao>,
        chamadas: AtomicUsize,
        ultimo: Mutex<Vec<String>>,
    }

    impl Falso {
        fn ok(stdout: &str) -> Self {
            Falso {
                resposta: Ok((0, stdout.to_string())),
                chamadas: AtomicUsize::new(0),
                ultimo: Mutex::new(Vec::new()),
            }
        }
    }

    impl Executor for Falso {
        fn executar(
            &self,
            comando: &[String],
            _cwd: Option<&Path>,
            _ambiente: &[(String, String)],
            _prazo: Duration,
        ) -> Result<Saida, FalhaExecucao> {
            self.chamadas.fetch_add(1, Ordering::SeqCst);
            *self.ultimo.lock().unwrap() = comando.to_vec();
            match &self.resposta {
                Ok((codigo, out)) => Ok(Saida {
                    codigo: *codigo,
                    stdout: out.clone().into_bytes(),
                    stderr: Vec::new(),
                }),
                Err(FalhaExecucao::Prazo) => Err(FalhaExecucao::Prazo),
                Err(FalhaExecucao::Inicio(n)) => Err(FalhaExecucao::Inicio(n)),
            }
        }
    }

    fn caminhos(base: &Path) -> Caminhos {
        let projeto = base.join("projeto");
        std::fs::create_dir_all(&projeto).unwrap();
        Caminhos {
            projeto: projeto.clone(),
            home: projeto.join(".claude"),
            estado: projeto.join(".claude").join("roteador"),
            config: None,
            tarefas: projeto.join(".claude").join("roteador").join("tarefas"),
            continuidade: base.join("cont"),
            raiz: projeto.clone(),
            catalogo: projeto.join(".context"),
            raiz_repositorio: projeto.clone(),
            execucao: projeto.join(".claude").join("roteador").join("execucao"),
            claude_usuario: base.join("claude"),
        }
    }

    fn base_temporaria(nome: &str) -> PathBuf {
        let base =
            std::env::temp_dir().join(format!("roteador-verif-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        base
    }

    fn gravar_estado(c: &Caminhos, sessoes: Value, cfg: Value) {
        std::fs::create_dir_all(&c.continuidade).unwrap();
        let estado = json!({"versao": 1, "sessoes": sessoes, "avisos": [], "relatorios": []});
        std::fs::write(c.continuidade.join("estado.json"), estado.to_string()).unwrap();
        std::fs::write(c.continuidade.join("config.json"), cfg.to_string()).unwrap();
    }

    fn ler_estado(c: &Caminhos) -> Value {
        serde_json::from_str(&std::fs::read_to_string(c.continuidade.join("estado.json")).unwrap())
            .unwrap()
    }

    fn sessao_limite(c: &Caminhos, minutos_atras: i64) -> Value {
        json!({
            "sid": "s1", "situacao": "limite", "tentativas": 0, "historico": [],
            "cwd": c.projeto.to_string_lossy(), "pedido": "corrige o bug",
            "limite": {"erro": "rate_limit", "detectado_em": escrever_iso(agora() - 600)},
            "proxima_verificacao": escrever_iso(agora() - minutos_atras * 60),
            "atualizado_em": escrever_iso(agora()),
        })
    }

    #[test]
    fn instrucao_das_execucoes_traz_um_comando_que_roda() {
        let base = base_temporaria("instrucao");
        let c = caminhos(&base);
        let falso = Falso::ok("{}");
        let v = Verificador::novo(&c, &falso);
        let texto = v.bloco_execucoes(&[json!({"slug": "minha-tarefa", "branch": "feature/x"})]);
        let exec = c.comando_execucao();
        assert!(
            texto.contains(&format!("`{exec} retomada <slug>")),
            "{texto}"
        );
        assert!(texto.contains(&format!("`{exec} verificar <slug>`")));
        assert!(exec.contains(&crate::instalar::aspas_shell(&exibir(&c.projeto))));
        // Nada de interpretador na frente do binário.
        assert!(texto.contains(&format!("seja `{exec} ")), "{texto}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn retomada_ok_conclui_a_sessao_e_avisa() {
        let base = base_temporaria("ok");
        let c = caminhos(&base);
        gravar_estado(
            &c,
            json!({"s1": sessao_limite(&c, 1)}),
            json!({"retomada_destacada": false, "claude_bin": "/falso/claude"}),
        );
        let falso = Falso::ok(r#"{"result": "feito", "subtype": "success", "session_id": "s1"}"#);
        let v = Verificador::novo(&c, &falso);
        assert_eq!(v.verificar(false).unwrap(), 0);
        let estado = ler_estado(&c);
        assert_eq!(estado["sessoes"]["s1"]["situacao"], "concluida");
        assert_eq!(estado["sessoes"]["s1"]["tentativas"], 1);
        assert!(estado["sessoes"]["s1"].get("retomada_pid").is_none());
        assert_eq!(falso.chamadas.load(Ordering::SeqCst), 1);
        let comando = falso.ultimo.lock().unwrap().clone();
        assert_eq!(&comando[..4], ["/falso/claude", "-p", "--resume", "s1"]);
        assert!(comando.last().unwrap().starts_with(MARCA));
        let avisos = estado["avisos"].as_array().unwrap();
        assert!(avisos
            .iter()
            .any(|a| a["texto"].as_str().unwrap().contains("terminou às")));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// O timer roda sem projeto; a sessão retomada usa as tarefas e execuções do projeto dela.
    #[test]
    fn retomada_usa_o_projeto_da_sessao() {
        let base = base_temporaria("outro-projeto");
        let c = caminhos(&base);
        let outro = base.canonicalize().unwrap().join("outro");
        let execucoes = outro.join(".claude/roteador/execucao");
        std::fs::create_dir_all(&execucoes).unwrap();
        std::fs::create_dir_all(outro.join("sub")).unwrap();
        std::fs::write(
            execucoes.join("minha-tarefa.json"),
            json!({"slug": "minha-tarefa", "situacao": "em_andamento", "session_id": "s1",
                   "passo_concluido": "push", "proximo_passo": "ci_branch",
                   "atualizado_em": escrever_iso(agora() - 700)})
            .to_string(),
        )
        .unwrap();
        let mut sessao = sessao_limite(&c, 1);
        sessao["cwd"] = json!(outro.join("sub").to_string_lossy());
        gravar_estado(
            &c,
            json!({"s1": sessao}),
            json!({"retomada_destacada": false, "claude_bin": "/falso/claude"}),
        );
        let falso = Falso::ok(r#"{"result": "feito", "subtype": "success", "session_id": "s1"}"#);
        assert_eq!(Verificador::novo(&c, &falso).verificar(false).unwrap(), 0);
        let instrucao = falso.ultimo.lock().unwrap().last().unwrap().clone();
        assert!(instrucao.contains("minha-tarefa"), "{instrucao}");
        assert!(
            instrucao.contains(&format!("--projeto {}", exibir(&outro))),
            "{instrucao}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn seco_nao_grava_nem_executa() {
        let base = base_temporaria("seco");
        let c = caminhos(&base);
        gravar_estado(
            &c,
            json!({"s1": sessao_limite(&c, 1)}),
            json!({"retomada_destacada": false}),
        );
        let antes = std::fs::read_to_string(c.continuidade.join("estado.json")).unwrap();
        let falso = Falso::ok("{}");
        Verificador::novo(&c, &falso).verificar(true).unwrap();
        let depois = std::fs::read_to_string(c.continuidade.join("estado.json")).unwrap();
        assert_eq!(antes, depois);
        assert_eq!(falso.chamadas.load(Ordering::SeqCst), 0);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn limite_de_novo_volta_para_a_fila_com_o_reset_do_texto() {
        let base = base_temporaria("limite");
        let c = caminhos(&base);
        gravar_estado(
            &c,
            json!({"s1": sessao_limite(&c, 1)}),
            json!({"retomada_destacada": false, "claude_bin": "/falso/claude"}),
        );
        let falso = Falso {
            resposta: Ok((
                1,
                r#"{"result": "You've hit your limit", "is_error": true}"#.into(),
            )),
            chamadas: AtomicUsize::new(0),
            ultimo: Mutex::new(Vec::new()),
        };
        Verificador::novo(&c, &falso).verificar(false).unwrap();
        let s = &ler_estado(&c)["sessoes"]["s1"];
        assert_eq!(s["situacao"], "limite");
        assert!(s["proxima_verificacao"].is_string());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn teto_conta_a_partir_do_reset() {
        let dia = 86_400;
        // (detectado há, reset em relação a agora, último reset, situação esperada)
        let casos = [
            (600, Some(5 * dia), None, "limite", 0),
            (5 * dia, Some(-600), None, "concluida", 1),
            (5 * dia, Some(-2 * dia), None, "abandonada", 0),
            (5 * dia, None, None, "abandonada", 0),
            (5 * dia, None, Some(-600), "concluida", 1),
        ];
        for (i, (ha, reset, ultimo, situacao, chamadas)) in casos.into_iter().enumerate() {
            let base = base_temporaria(&format!("teto-{i}"));
            let c = caminhos(&base);
            let mut s = sessao_limite(&c, 1);
            let em = |d: Option<i64>| iso(d.map(|d| agora() + d));
            s["primeira_deteccao"] = em(Some(-ha));
            s["limite"]["detectado_em"] = em(Some(-ha));
            s["limite"]["reset_em"] = em(reset);
            s["ultimo_reset"] = em(ultimo);
            if reset.is_some_and(|r| r > 0) {
                s["proxima_verificacao"] = em(reset);
            }
            gravar_estado(
                &c,
                json!({"s1": s}),
                json!({"retomada_destacada": false, "claude_bin": "/falso/claude"}),
            );
            let falso =
                Falso::ok(r#"{"result": "feito", "subtype": "success", "session_id": "s1"}"#);
            Verificador::novo(&c, &falso).verificar(false).unwrap();
            let estado = ler_estado(&c);
            assert_eq!(estado["sessoes"]["s1"]["situacao"], situacao, "caso {i}");
            assert_eq!(falso.chamadas.load(Ordering::SeqCst), chamadas, "caso {i}");
            let _ = std::fs::remove_dir_all(&base);
        }
    }

    #[test]
    fn prazo_vencido_volta_para_a_fila() {
        let base = base_temporaria("prazo");
        let c = caminhos(&base);
        gravar_estado(
            &c,
            json!({"s1": sessao_limite(&c, 1)}),
            json!({"retomada_destacada": false, "claude_bin": "/falso/claude"}),
        );
        let falso = Falso {
            resposta: Err(FalhaExecucao::Prazo),
            chamadas: AtomicUsize::new(0),
            ultimo: Mutex::new(Vec::new()),
        };
        Verificador::novo(&c, &falso).verificar(false).unwrap();
        let s = &ler_estado(&c)["sessoes"]["s1"];
        assert_eq!(s["situacao"], "limite");
        assert_eq!(
            s["historico"].as_array().unwrap().last().unwrap()["motivo"],
            "timeout"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Pausa longa em conversa grande, com o ponto salvo. Os horários são em segundos atrás.
    struct Pausa {
        tokens: u64,
        subagente: &'static str,
        pedido: i64,
        mensagem: Option<i64>,
        recado: Option<i64>,
        ponto: i64,
        limite: i64,
        origem: Option<&'static str>,
        cfg: Value,
    }

    /// Caso em que a retomada limpa vale; cada teste muda uma condição.
    fn pausa() -> Pausa {
        Pausa {
            tokens: 200_000,
            subagente: "completed",
            pedido: 9000,
            mensagem: Some(8900),
            recado: None,
            ponto: 7300,
            limite: 7200,
            origem: None,
            cfg: json!({}),
        }
    }

    /// Roda o verificador sobre a pausa; devolve o comando usado e o estado final.
    fn retomar_pausa(nome: &str, p: Pausa) -> (Vec<String>, Value) {
        let base = base_temporaria(nome);
        let c = caminhos(&base);
        let tid = "T-20260101-0001";
        let conversa = base.join("s1.jsonl");
        let uso = json!({"type": "assistant", "message": {"model": "claude-opus-5-6",
            "usage": {"input_tokens": p.tokens}}});
        // O erro de limite entra como resposta sintética, sem uso.
        let erro = json!({"type": "assistant", "message": {"model": "<synthetic>",
            "usage": {"input_tokens": 0}}});
        std::fs::write(&conversa, format!("{uso}\n{erro}\n")).unwrap();
        std::fs::create_dir_all(&c.tarefas).unwrap();
        std::fs::write(
            c.tarefas.join(format!("{tid}.json")),
            json!({"id": tid, "titulo": "bug", "estado": "em_andamento",
                "subagentes": [{"id": "a1", "estado": p.subagente}]})
            .to_string(),
        )
        .unwrap();
        let modelo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modelos/config.json");
        std::fs::copy(modelo, c.home.join("roteador.config.json")).unwrap();
        let pasta = c.estado.join("relatorios/2026/01");
        std::fs::create_dir_all(&pasta).unwrap();
        std::fs::write(
            pasta.join(format!("{tid}-bug.md")),
            format!(
                "---\ntarefa: {tid}\ntitulo: bug\nprojeto: app\ntipo: correcao\nsituacao: parcial\n\
                 inicio: {0}\nfim: {0}\n---\n\n## Objetivo\na\n\n## O que foi feito\nb\n\n\
                 ## Resultado\nc\n\n## Pendências\nfalta o teste\n",
                escrever_iso(agora() - p.ponto)
            ),
        )
        .unwrap();
        let mut s = sessao_limite(&c, 1);
        s["transcript"] = json!(conversa.to_string_lossy());
        s["pedido_em"] = json!(escrever_iso(agora() - p.pedido));
        if let Some(m) = p.mensagem {
            s["mensagem_em"] = json!(escrever_iso(agora() - m));
        }
        if let Some(r) = p.recado {
            s["turnos_de_recado"] = json!([{"de": escrever_iso(agora() - r), "ate": null}]);
        }
        s["limite"]["detectado_em"] = json!(escrever_iso(agora() - p.limite));
        s["limite"]["tarefa_id"] = json!(tid);
        if let Some(o) = p.origem {
            s["origem"] = json!(o);
        }
        let mut cfg = json!({"retomada_destacada": false, "claude_bin": "/falso/claude"});
        cfg.as_object_mut()
            .unwrap()
            .extend(p.cfg.as_object().unwrap().clone());
        gravar_estado(&c, json!({"s1": s}), cfg);
        let falso = Falso::ok(r#"{"result": "relatório da retomada", "subtype": "success"}"#);
        Verificador::novo(&c, &falso).verificar(false).unwrap();
        let comando = falso.ultimo.lock().unwrap().clone();
        let estado = ler_estado(&c);
        let _ = std::fs::remove_dir_all(&base);
        (comando, estado)
    }

    #[test]
    fn pausa_longa_em_conversa_grande_retoma_do_ponto_salvo() {
        let (comando, estado) = retomar_pausa("limpa", pausa());
        assert!(!comando.contains(&"--resume".to_string()), "{comando:?}");
        assert!(!comando.contains(&"--fork-session".to_string()));
        let texto = comando.last().unwrap();
        for parte in ["conversa limpa", "corrige o bug", "falta o teste"] {
            assert!(texto.contains(parte), "{parte}: {texto}");
        }
        // O dono está na sessão original: o relatório da conversa nova vai para ela.
        let fila = estado["relatorios"].as_array().unwrap();
        assert_eq!(fila.len(), 1, "{estado}");
        assert_eq!(fila[0]["destino"], "s1");
        assert!(texto_simples(&fila[0]["texto"]).contains("relatório da retomada"));
    }

    #[test]
    fn sem_todas_as_condicoes_a_mesma_conversa_e_reaberta() {
        let casos = [
            (
                "pequena",
                Pausa {
                    tokens: 50_000,
                    ..pausa()
                },
            ),
            (
                "pela-metade",
                Pausa {
                    subagente: "interrompido",
                    ..pausa()
                },
            ),
            (
                "pausa-curta",
                Pausa {
                    ponto: 1900,
                    limite: 1800,
                    ..pausa()
                },
            ),
            (
                "desligada",
                Pausa {
                    cfg: json!({"retomada_limpa": false}),
                    ..pausa()
                },
            ),
            // Já nasceu de uma retomada: o relatório iria para a sessão errada.
            (
                "com-origem",
                Pausa {
                    origem: Some("s0"),
                    ..pausa()
                },
            ),
            // Ponto de um pedido anterior, embora perto do limite.
            (
                "outro-pedido",
                Pausa {
                    pedido: 7250,
                    ..pausa()
                },
            ),
            // Mensagem curta depois do ponto: não vira pedido, mas o ponto não a contém.
            (
                "mensagem-depois-do-ponto",
                Pausa {
                    mensagem: Some(7250),
                    ..pausa()
                },
            ),
            // A sessão, chamada pelo roteador, trabalhou depois da parada e morreu.
            (
                "trabalho-depois-da-parada",
                Pausa {
                    recado: Some(600),
                    ..pausa()
                },
            ),
            // Estado gravado por versão anterior, sem o horário da última mensagem.
            (
                "sem-hora-da-mensagem",
                Pausa {
                    mensagem: None,
                    ..pausa()
                },
            ),
            // Ponto deste pedido, mas horas antes do limite: o que veio depois ficaria de fora.
            (
                "ponto-antigo",
                Pausa {
                    pedido: 8 * 3600 + 60,
                    ponto: 8 * 3600,
                    ..pausa()
                },
            ),
            (
                "fora-da-janela",
                Pausa {
                    ponto: 7200 + PONTO_ANTES_DO_LIMITE_S + 60,
                    ..pausa()
                },
            ),
        ];
        for (nome, p) in casos {
            let (comando, _) = retomar_pausa(nome, p);
            assert!(comando.contains(&"--resume".to_string()), "{nome}");
        }
    }

    #[test]
    fn ponto_dentro_da_janela_ou_depois_do_limite_vale() {
        for (nome, ponto) in [
            ("na-janela", 7200 + PONTO_ANTES_DO_LIMITE_S - 60),
            ("depois", 7000),
        ] {
            let (comando, _) = retomar_pausa(nome, Pausa { ponto, ..pausa() });
            assert!(!comando.contains(&"--resume".to_string()), "{nome}");
        }
    }

    #[test]
    fn duas_vagas_terceira_espera() {
        let base = base_temporaria("vagas");
        let c = caminhos(&base);
        let mut sessoes = Map::new();
        for sid in ["s1", "s2", "s3"] {
            let mut s = sessao_limite(&c, 1);
            s["sid"] = json!(sid);
            sessoes.insert(sid.into(), s);
        }
        gravar_estado(
            &c,
            Value::Object(sessoes),
            json!({"retomada_destacada": false, "claude_bin": "/falso/claude", "max_retomadas_paralelas": 2}),
        );
        let falso = Falso::ok(r#"{"result": "ok", "subtype": "success"}"#);
        Verificador::novo(&c, &falso).verificar(false).unwrap();
        assert_eq!(falso.chamadas.load(Ordering::SeqCst), 2);
        let estado = ler_estado(&c);
        assert_eq!(estado["sessoes"]["s3"]["situacao"], "limite");
        let log = std::fs::read_to_string(c.continuidade.join("log.jsonl")).unwrap();
        assert!(log.contains("retomada_paralela_negada"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn trava_global_ocupada_nao_faz_nada() {
        let base = base_temporaria("trava");
        let c = caminhos(&base);
        gravar_estado(
            &c,
            json!({"s1": sessao_limite(&c, 1)}),
            json!({"claude_bin": "/x"}),
        );
        let _t = travar(&c.continuidade.join("verificar.lock"), Duration::ZERO).unwrap();
        let falso = Falso::ok("{}");
        // A trava do `flock` é por descrição de arquivo aberto: outro `open` não a herda.
        assert_eq!(Verificador::novo(&c, &falso).verificar(false).unwrap(), 0);
        assert_eq!(falso.chamadas.load(Ordering::SeqCst), 0);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn executor_real_respeita_o_prazo() {
        if cfg!(windows) {
            return;
        }
        let inicio = Instant::now();
        let r = ExecutorReal.executar(
            &["sleep".to_string(), "5".to_string()],
            None,
            &[],
            Duration::from_millis(300),
        );
        assert_eq!(r.unwrap_err(), FalhaExecucao::Prazo);
        assert!(inicio.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn executor_real_captura_saida_e_codigo() {
        if cfg!(windows) {
            return;
        }
        let r = ExecutorReal
            .executar(
                &[
                    "sh".into(),
                    "-c".into(),
                    "echo oi; echo erro >&2; exit 3".into(),
                ],
                None,
                &[],
                Duration::from_secs(5),
            )
            .unwrap();
        assert_eq!(r.codigo, 3);
        assert_eq!(String::from_utf8_lossy(&r.stdout), "oi\n");
        assert_eq!(String::from_utf8_lossy(&r.stderr), "erro\n");
        let erro = ExecutorReal.executar(
            &["/nao/existe/claude".into()],
            None,
            &[],
            Duration::from_secs(1),
        );
        assert_eq!(
            erro.unwrap_err(),
            FalhaExecucao::Inicio("arquivo_inexistente")
        );
    }

    #[test]
    fn carimbo_utc() {
        assert_eq!(carimbo(0), "19700101000000");
    }
}
