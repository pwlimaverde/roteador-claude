//! Continuidade após limite de uso: o que roda nos ganchos.
//!
//! Estado (`estado.json` sob a trava `estado.lock`, 5 s, gravação atômica com o
//! temporário `estado.<pid>.tmp` e sem `\n` no fim), log privado (`log.jsonl`, girado
//! em 1 MB para `log.1.jsonl`), linha de status e textos. O verificador do
//! agendador (`verificar`) fica em `verificador.rs`, sobre este mesmo estado.

use crate::armazem::{acrescentar_linha, gravar_atomico, nome_do_erro, travar};
use crate::brutos::{self, Origem};
use crate::caminhos::{real, Caminhos};
use crate::relogio::{agora, hora_local, reset_do_texto};
use crate::{cota, execucao, relatorio, roteador, tarefas};
use roteador_nucleo::formato;
use roteador_nucleo::interno::PREFIXOS_RETORNO_INTERNO;
use roteador_nucleo::json::{
    campo, lista_mut, numero, objeto_mut, ou, texto_cheio, texto_simples, verdadeiro,
};
use roteador_nucleo::mascarar::mascarar;
use roteador_nucleo::tempo::{escrever_iso, ler_iso};
use roteador_nucleo::texto::{colapsar_espacos, cortar, lstrip, splitlines, strip, tamanho};
use serde_json::{json, Map, Value};
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Prefixo da instrução de retomada.
pub const MARCA: &str = "[continuidade]";
/// Variável presente no ambiente do `claude -p` que o verificador dispara.
pub const ENV_ORIGEM: &str = "ROTEADOR_CONTINUIDADE_ORIGEM";
const JANELA_DEDUP_AVISO_S: i64 = 60;
const ORCAMENTO_RELATORIOS: usize = 6000;
pub const MARCA_DESPERTAR: &str = "[continuidade:despertar]";
const JANELA_DESPERTAR_MIN: i64 = 30;
const SITUACOES_FINAIS: [&str; 7] = [
    "concluida",
    "continuada",
    "abandonada",
    "retomada_por_outro",
    "retomada_nativa",
    "assumida",
    "falha",
];

/// Erro que aborta o evento sem gravar.
#[derive(Debug)]
pub struct Falha(pub &'static str);

impl From<io::Error> for Falha {
    fn from(e: io::Error) -> Self {
        Falha(nome_do_erro(&e))
    }
}

/// Configuração padrão da continuidade (`PADRAO`), sobreposta por `config.json` da máquina.
fn padrao() -> Map<String, Value> {
    let v = json!({
        "intervalo_min": 15,
        "margem_reset_min": 3,
        "carencia_nativa_min": 20,
        "max_tentativas": 6,
        "teto_horas": 30,
        "backoff_max_min": 240,
        "timeout_retomada_min": 240,
        "erros_retomaveis": ["rate_limit", "server_error"],
        "permissao": null,
        "claude_bin": null,
        "notificar_cmd": null,
        "acordar_sessao": true,
        "andamento_min": 30,
        "max_despertares_hora": 4,
        "max_despertares_relatorio": 3,
        "espera_despertar_min": 60,
        "validade_sinal_horas": 24,
        "max_retomadas_paralelas": 2,
        "retomada_destacada": "auto",
        "oom_score_adj_trabalhador": 900,
        "pausa_cota_pct": 90,
        "retomada_limpa": true,
        "retomada_limpa_min": 60,
        "retomada_limpa_tokens": 150_000,
    });
    v.as_object().cloned().unwrap_or_default()
}

/// Número da configuração em segundos a partir de minutos/horas (`timedelta(minutes=x)`).
pub(crate) fn minutos(cfg: &Map<String, Value>, chave: &str) -> f64 {
    cfg.get(chave).and_then(numero).unwrap_or(0.0) * 60.0
}

pub(crate) fn num(cfg: &Map<String, Value>, chave: &str) -> f64 {
    cfg.get(chave).and_then(numero).unwrap_or(0.0)
}

pub fn de_iso(v: &Value) -> Option<i64> {
    texto_cheio(v).and_then(ler_iso)
}

pub fn iso(t: Option<i64>) -> Value {
    t.map(|s| json!(escrever_iso(s))).unwrap_or(Value::Null)
}

pub(crate) fn agora_iso() -> Value {
    json!(escrever_iso(agora()))
}

/// `(sid or "?")[:8]`.
pub fn curto(sid: &Value) -> Value {
    let texto = match sid {
        v if !verdadeiro(v) => "?".to_string(),
        v => texto_simples(v),
    };
    json!(roteador_nucleo::texto::fatiar(&texto, 8))
}

/// Texto mascarado, numa linha, cortado em `limite` caracteres.
pub fn resumo(texto: &str, limite: usize) -> String {
    cortar(strip(&colapsar_espacos(&mascarar(texto))), limite)
}

/// `os.path.normcase(os.path.normpath(cwd))`.
pub fn norm(cwd: &Value) -> Option<String> {
    let texto = texto_cheio(cwd)?;
    Some(normpath(texto))
}

#[cfg(not(windows))]
fn normpath(caminho: &str) -> String {
    if caminho.is_empty() {
        return ".".into();
    }
    let barras = caminho.len() - caminho.trim_start_matches('/').len();
    let inicio = match barras {
        0 => "",
        2 => "//",
        _ => "/",
    };
    let mut partes: Vec<&str> = Vec::new();
    for parte in caminho.split('/') {
        match parte {
            "" | "." => {}
            ".." if partes.last().is_some_and(|p| *p != "..") => {
                partes.pop();
            }
            ".." if !inicio.is_empty() => {}
            outra => partes.push(outra),
        }
    }
    let corpo = partes.join("/");
    let saida = format!("{inicio}{corpo}");
    if saida.is_empty() {
        ".".into()
    } else {
        saida
    }
}

#[cfg(windows)]
fn normpath(caminho: &str) -> String {
    // `ntpath.normcase(ntpath.normpath(x))`: barras invertidas, minúsculas, sem `.`/`..`.
    let caminho = caminho.replace('/', "\\").to_lowercase();
    let (unidade, resto) = match caminho.find(':') {
        Some(i) if i == 1 => caminho.split_at(2),
        _ => ("", caminho.as_str()),
    };
    let absoluto = resto.starts_with('\\');
    let mut partes: Vec<&str> = Vec::new();
    for parte in resto.split('\\') {
        match parte {
            "" | "." => {}
            ".." if partes.last().is_some_and(|p| *p != "..") => {
                partes.pop();
            }
            ".." if absoluto => {}
            outra => partes.push(outra),
        }
    }
    let corpo = partes.join("\\");
    let saida = format!("{unidade}{}{corpo}", if absoluto { "\\" } else { "" });
    if saida.is_empty() {
        ".".into()
    } else {
        saida
    }
}

#[cfg(not(windows))]
const SEP: &str = "/";
#[cfg(windows)]
const SEP: &str = "\\";

/// Últimas linhas (até 256 kB) de um arquivo de texto.
pub fn cauda(caminho: &str, bytes_max: u64) -> Vec<String> {
    if caminho.is_empty() {
        return Vec::new();
    }
    let ler = || -> io::Result<Vec<u8>> {
        let mut arquivo = fs::File::open(caminho)?;
        let tamanho = arquivo.seek(SeekFrom::End(0))?;
        arquivo.seek(SeekFrom::Start(tamanho.saturating_sub(bytes_max)))?;
        let mut bytes = Vec::new();
        arquivo.read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    match ler() {
        Ok(bytes) => splitlines(&String::from_utf8_lossy(&bytes))
            .into_iter()
            .map(str::to_string)
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// O processo existe? (`/proc` ou `kill -0` no Unix; `tasklist` no Windows).
pub fn processo_vivo(pid: i64) -> bool {
    if pid <= 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        // `kill -0` dá erro também por permissão (processo de outro usuário, vivo);
        // a saída "not permitted" conta como vivo (o processo é de outro usuário).
        match Command::new("kill")
            .arg("-0")
            .arg(pid.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
        {
            Ok(s) => {
                s.status.success()
                    || String::from_utf8_lossy(&s.stderr)
                        .to_lowercase()
                        .contains("not permitted")
            }
            Err(_) => false,
        }
    }
    #[cfg(windows)]
    {
        // Sem `unsafe` (OpenProcess): consulta pelo `tasklist` (D49).
        match Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        {
            Ok(s) => String::from_utf8_lossy(&s.stdout).contains(&format!("\"{pid}\"")),
            Err(_) => false,
        }
    }
}

/// Contexto da continuidade para um processo do gancho.
pub struct Continuidade<'a> {
    pub c: &'a Caminhos,
    pub maquina: String,
    pub origem: Option<String>,
    /// Pedido de relatório a fazer nesta parada: (tarefa, texto).
    relatorio_pendente: Option<(String, String)>,
    notificacoes: Vec<(Map<String, Value>, String)>,
}

impl<'a> Continuidade<'a> {
    pub fn nova(c: &'a Caminhos) -> Self {
        Continuidade {
            c,
            maquina: crate::caminhos::maquina(),
            relatorio_pendente: None,
            origem: std::env::var(ENV_ORIGEM).ok().filter(|v| !v.is_empty()),
            notificacoes: Vec::new(),
        }
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.c.continuidade
    }

    fn arq_estado(&self) -> PathBuf {
        self.dir().join("estado.json")
    }

    pub fn carregar_config(&self) -> Map<String, Value> {
        let mut cfg = padrao();
        if let Ok(texto) = fs::read_to_string(self.dir().join("config.json")) {
            if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&texto) {
                for (k, v) in m {
                    cfg.insert(k, v);
                }
            }
        }
        if let Some(v) = std::env::var("ROTEADOR_CONTINUIDADE_PERMISSAO")
            .ok()
            .filter(|v| !v.is_empty())
        {
            cfg.insert("permissao".into(), json!(v));
        }
        if let Some(v) = std::env::var("ROTEADOR_CONTINUIDADE_CLAUDE")
            .ok()
            .filter(|v| !v.is_empty())
        {
            cfg.insert("claude_bin".into(), json!(v));
        }
        cfg
    }

    // ------------------------------------------------------------ estado
    pub fn ler_estado(&self) -> Map<String, Value> {
        let mut estado = fs::read_to_string(self.arq_estado())
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| match v {
                Value::Object(m) => Some(m),
                _ => None,
            })
            .unwrap_or_default();
        estado.entry("versao").or_insert(json!(1));
        // `setdefault` não troca um valor de outro tipo; aqui o tipo errado vira o vazio
        // (em vez de perder o evento).
        objeto_mut(&mut estado, "sessoes");
        lista_mut(&mut estado, "avisos");
        lista_mut(&mut estado, "relatorios");
        estado
    }

    /// Guarda uma cópia do estado ilegível antes de ele ser regravado: ele tem todas as sessões.
    /// Sem conseguir ler ou copiar, devolve o erro, e nada é gravado por cima.
    fn preservar_ilegivel(&self) -> io::Result<()> {
        let arquivo = self.arq_estado();
        let bytes = match fs::read(&arquivo) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        if serde_json::from_slice::<Value>(&bytes).is_ok_and(|v| v.is_object()) {
            return Ok(());
        }
        let nome = format!("estado.ilegivel-{}-{}.json", agora(), std::process::id());
        let temporario = self.dir().join(format!("{nome}.tmp"));
        gravar_atomico(&self.dir().join(&nome), &temporario, &bytes)?;
        self.registrar_log(
            "estado_ilegivel",
            &[("copia", json!(nome)), ("bytes", json!(bytes.len()))],
        );
        Ok(())
    }

    fn gravar_estado(&self, estado: &Map<String, Value>) -> io::Result<()> {
        fs::create_dir_all(self.dir())?;
        let temporario = self
            .dir()
            .join(format!("estado.{}.tmp", std::process::id()));
        let texto = formato::recuado(&Value::Object(estado.clone()), 1);
        gravar_atomico(&self.arq_estado(), &temporario, texto.as_bytes())
    }

    /// Lê o estado sob a trava, aplica `corpo` e grava (`gravar=false`: só leitura).
    pub fn com_estado<T, F>(&mut self, gravar: bool, corpo: F) -> Result<T, Falha>
    where
        F: FnOnce(&mut Self, &mut Map<String, Value>) -> Result<T, Falha>,
    {
        fs::create_dir_all(self.dir())?;
        let resultado = {
            let _trava = travar(&self.dir().join("estado.lock"), Duration::from_secs(5))?;
            if gravar {
                self.preservar_ilegivel()?;
            }
            let mut estado = self.ler_estado();
            let saida = corpo(self, &mut estado)?;
            if gravar {
                podar(&mut estado);
                self.gravar_estado(&estado)?;
                self.gravar_status_linha(&estado);
            }
            saida
        };
        // Notificação externa só depois de soltar a trava.
        self.enviar_notificacoes();
        Ok(resultado)
    }

    fn gravar_status_linha(&self, estado: &Map<String, Value>) {
        let sessoes: Vec<&Value> = estado
            .get("sessoes")
            .and_then(Value::as_object)
            .map(|m| m.values().collect())
            .unwrap_or_default();
        let esperando: Vec<&&Value> = sessoes
            .iter()
            .filter(|s| matches!(campo(s, "situacao").as_str(), Some("limite" | "retomando")))
            .collect();
        let texto = if esperando.is_empty() {
            String::new()
        } else {
            let momento = agora();
            let proxima = esperando
                .iter()
                .filter(|s| campo(s, "situacao").as_str() == Some("limite"))
                .map(|s| de_iso(campo(s, "proxima_verificacao")).unwrap_or(momento))
                .min();
            let rodando = esperando
                .iter()
                .filter(|s| campo(s, "situacao").as_str() == Some("retomando"))
                .count();
            let mut partes = vec![format!(
                "continuidade: {} sessão(ões) parada(s) por limite",
                esperando.len()
            )];
            if let Some(p) = proxima {
                partes.push(format!("retoma ~{}", hora_local(Some(p))));
            }
            if rodando > 0 {
                partes.push(format!("{rodando} retomando agora"));
            }
            format!("{}\n", partes.join(" · "))
        };
        let _ = fs::write(self.dir().join("status.txt"), texto);
    }

    /// Uma linha no `log.jsonl` (girado acima de 1 MB). Erro de E/S é ignorado.
    pub fn registrar_log(&self, evento: &str, dados: &[(&str, Value)]) {
        let _ = fs::create_dir_all(self.dir());
        let log = self.dir().join("log.jsonl");
        if fs::metadata(&log).is_ok_and(|m| m.len() > 1_000_000) {
            let _ = fs::rename(&log, self.dir().join("log.1.jsonl"));
        }
        let mut linha = Map::new();
        linha.insert("em".into(), agora_iso());
        linha.insert("maquina".into(), json!(self.maquina));
        linha.insert("evento".into(), json!(evento));
        for (k, v) in dados {
            linha.insert((*k).into(), v.clone());
        }
        let _ = acrescentar_linha(
            &log,
            &format!("{}\n", formato::compacto(&Value::Object(linha))),
        );
    }

    pub(crate) fn avisar(
        &mut self,
        estado: &mut Map<String, Value>,
        cfg: &Map<String, Value>,
        cwd: &Value,
        texto: String,
        externo: bool,
    ) {
        lista_mut(estado, "avisos").push(json!({
            "em": agora_iso(), "cwd": norm(cwd), "texto": texto, "entregue": false,
        }));
        self.registrar_log("aviso", &[("texto", json!(texto))]);
        if externo {
            self.notificacoes.push((cfg.clone(), texto));
        }
    }

    fn enviar_notificacoes(&mut self) {
        let fila = std::mem::take(&mut self.notificacoes);
        for (cfg, texto) in fila {
            self.notificar(&cfg, &texto);
        }
    }

    /// Mensagem no stderr (journal no VPS) e no `notificar_cmd`, com 5 s de prazo.
    fn notificar(&self, cfg: &Map<String, Value>, texto: &str) {
        let mensagem = format!("[{}] continuidade: {texto}", self.maquina);
        let _ = writeln!(io::stderr(), "{mensagem}");
        let comando: Vec<String> = match cfg.get("notificar_cmd") {
            Some(Value::Array(l)) => l.iter().map(texto_simples).collect(),
            Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
            _ => return,
        };
        let Some((programa, args)) = comando.split_first() else {
            return;
        };
        let resultado = (|| -> Result<(), &'static str> {
            let mut filho = Command::new(programa)
                .args(args)
                .envs(self.c.ambiente_filho())
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| nome_do_erro(&e))?;
            if let Some(mut entrada) = filho.stdin.take() {
                let _ = entrada.write_all(mensagem.as_bytes());
            }
            let limite = Instant::now() + Duration::from_secs(5);
            loop {
                match filho.try_wait() {
                    Ok(Some(_)) => return Ok(()),
                    Ok(None) if Instant::now() < limite => {
                        std::thread::sleep(Duration::from_millis(20))
                    }
                    Ok(None) => {
                        let _ = filho.kill();
                        let _ = filho.wait();
                        return Err("tempo_esgotado");
                    }
                    Err(e) => return Err(nome_do_erro(&e)),
                }
            }
        })();
        if let Err(erro) = resultado {
            self.registrar_log("notificacao_falhou", &[("erro", json!(erro))]);
        }
    }

    // ------------------------------------------------------------ projeto
    pub(crate) fn no_projeto(&self, cwd: &Value) -> bool {
        let Some(cwd) = texto_cheio(cwd) else {
            return false;
        };
        // Os dois lados pelo caminho real: um pode vir por link ou nome curto do Windows.
        let normal = |p: &Path| normpath(&real(p).to_string_lossy());
        let alvo = normal(Path::new(cwd));
        let raiz = normal(&self.c.raiz_repositorio);
        alvo == raiz || alvo.starts_with(&format!("{raiz}{SEP}"))
    }

    fn execucoes_pendentes(&self, cwd: &Value) -> String {
        if !self.no_projeto(cwd) {
            return String::new();
        }
        execucao::resumo_pendentes(self.c, Some(5))
    }

    fn regras_da_sessao(&self, sid: &str, cwd: &Value, source: &Value) -> String {
        if !self.no_projeto(cwd) {
            return String::new();
        }
        roteador::regras_para_sessao(self.c, sid, source)
    }

    fn tarefa_corrente_do_roteador(&self, s: &Map<String, Value>) -> Option<String> {
        if !self.no_projeto_ou_cwd(s) {
            return None;
        }
        roteador::tarefa_corrente(self.c, s.get("sid")?.as_str()?)
    }

    /// `no_projeto(_proj(s) or s.get("cwd"))`.
    fn no_projeto_ou_cwd(&self, s: &Map<String, Value>) -> bool {
        let alvo = ou(proj(s), s.get("cwd").unwrap_or(&Value::Null));
        self.no_projeto(alvo)
    }

    // ------------------------------------------------------- relatórios
    fn retirar_relatorios<F>(
        &self,
        estado: &mut Map<String, Value>,
        sid: &str,
        elegivel: F,
        orcamento: usize,
    ) -> (Vec<String>, Vec<usize>)
    where
        F: Fn(&Value) -> bool,
    {
        let mut blocos = Vec::new();
        let mut retirados = Vec::new();
        let mut usado = 0usize;
        for (i, rel) in lista_mut(estado, "relatorios").iter_mut().enumerate() {
            if verdadeiro(campo(rel, "entregue_em"))
                || verdadeiro(campo(rel, "entregue_pendente_em"))
                || !elegivel(rel)
            {
                continue;
            }
            let texto = match campo(rel, "texto") {
                v if !verdadeiro(v) => String::new(),
                v => texto_simples(v),
            };
            if !blocos.is_empty() && usado + tamanho(&texto) > orcamento {
                break;
            }
            usado += tamanho(&texto);
            let Some(m) = rel.as_object_mut() else {
                continue;
            };
            m.insert("entregue_pendente_em".into(), agora_iso());
            m.insert("entregue_a".into(), json!(sid));
            let origem = if verdadeiro(campo(rel, "fork")) {
                format!(" (fork {})", texto_simples(&curto(campo(rel, "fork"))))
            } else {
                String::new()
            };
            blocos.push(format!(
                "--- relatório de {}{origem} ---\n{texto}\n--- fim do relatório ---",
                hora_local(de_iso(campo(rel, "em")))
            ));
            retirados.push(i);
        }
        (blocos, retirados)
    }

    fn relatorios_pendentes(
        &self,
        estado: &mut Map<String, Value>,
        sid: &str,
        cwd: &Value,
        orcamento: usize,
    ) -> String {
        let alvo = norm(cwd);
        let elegivel = |rel: &Value| {
            let destino = campo(rel, "destino");
            destino.as_str() == Some(sid)
                || (campo(rel, "cwd").as_str().map(str::to_string) == alvo
                    && self.sessao_viva(&texto_simples(destino)).is_none())
        };
        let (blocos, retirados) = self.retirar_relatorios(estado, sid, elegivel, orcamento);
        let lista = lista_mut(estado, "relatorios");
        for i in retirados {
            let id = lista
                .get(i)
                .map(|r| campo(r, "id").clone())
                .unwrap_or(Value::Null);
            self.registrar_log(
                "relatorio_entregue",
                &[("sessao", curto(&json!(sid))), ("id", id)],
            );
        }
        if blocos.is_empty() {
            return String::new();
        }
        format!(
            "[continuidade] Resultado da retomada automática (relatório final da sessão que continuou o \
             trabalho depois do limite; ainda não mostrado ao dono). Apresente-o ao dono nesta resposta, \
             antes de tratar a mensagem dele:\n{}",
            blocos.join("\n")
        )
    }

    fn avisos_pendentes(
        &self,
        estado: &mut Map<String, Value>,
        cfg: &Map<String, Value>,
        cwd: &Value,
    ) -> String {
        let alvo = norm(cwd);
        let mut linhas = Vec::new();
        for aviso in lista_mut(estado, "avisos").iter_mut() {
            let cwd_aviso = campo(aviso, "cwd");
            let deste = cwd_aviso.is_null() || cwd_aviso.as_str().map(str::to_string) == alvo;
            if !verdadeiro(campo(aviso, "entregue")) && deste {
                linhas.push(format!(
                    "- {}: {}",
                    hora_local(de_iso(campo(aviso, "em"))),
                    texto_simples(campo(aviso, "texto"))
                ));
                if let Some(m) = aviso.as_object_mut() {
                    m.insert("entregue".into(), json!(true));
                }
            }
        }
        let esperando = estado
            .get("sessoes")
            .and_then(Value::as_object)
            .is_some_and(|m| {
                m.values().any(|s| {
                    campo(s, "situacao").as_str() == Some("limite")
                        && norm(ou(campo(s, "cwd_projeto"), campo(s, "cwd"))) == alvo
                })
            });
        let momento = agora();
        let ultima = de_iso(estado.get("ultima_verificacao").unwrap_or(&Value::Null));
        let ja_avisou = de_iso(estado.get("alerta_agendador_em").unwrap_or(&Value::Null));
        let parado =
            ultima.is_none_or(|u| (momento - u) as f64 > 3.0 * minutos(cfg, "intervalo_min"));
        if esperando && parado && ja_avisou.is_none_or(|j| momento - j > 3600) {
            estado.insert("alerta_agendador_em".into(), iso(Some(momento)));
            linhas.push(format!(
                "- ATENÇÃO: há sessão parada por limite e o agendador da continuidade não roda desde \
                 {}; confira o timer (ver tooling.md).",
                ultima.map(|u| hora_local(Some(u))).unwrap_or_else(|| "nunca".into())
            ));
        }
        if linhas.is_empty() {
            return String::new();
        }
        format!(
            "[continuidade] Eventos de limite/retomada automática desde a última mensagem:\n{}",
            linhas.join("\n")
        )
    }

    /// Relatórios guardados (primeiro) e avisos pendentes para a sessão `sid`.
    fn para_a_original(
        &self,
        estado: &mut Map<String, Value>,
        cfg: &Map<String, Value>,
        sid: &str,
        s: &Map<String, Value>,
        ocupado: usize,
    ) -> String {
        // Os avisos olham todas as sessões: a desta precisa estar atualizada no estado.
        if let Some(sessoes) = estado.get_mut("sessoes").and_then(Value::as_object_mut) {
            sessoes.insert(sid.to_string(), Value::Object(s.clone()));
        }
        let orcamento = ORCAMENTO_RELATORIOS.saturating_sub(ocupado).max(2000);
        let relatorios = self.relatorios_pendentes(estado, sid, proj(s), orcamento);
        let avisos = self.avisos_pendentes(estado, cfg, proj(s));
        juntar(&[&relatorios, &avisos])
    }

    fn confirmar_relatorios(&self, estado: &mut Map<String, Value>, sid: &str) -> Vec<Value> {
        let mut ids = Vec::new();
        for rel in lista_mut(estado, "relatorios").iter_mut() {
            if verdadeiro(campo(rel, "entregue_pendente_em"))
                && campo(rel, "entregue_a").as_str() == Some(sid)
                && !verdadeiro(campo(rel, "entregue_em"))
            {
                ids.push(campo(rel, "id").clone());
                if let Some(m) = rel.as_object_mut() {
                    m.insert("entregue_em".into(), agora_iso());
                    m.shift_remove("entregue_pendente_em");
                }
            }
        }
        ids
    }

    /// Devolve para a fila relatórios injetados e não confirmados (desta sessão ou vencidos).
    pub fn devolver_pendentes(
        &self,
        estado: &mut Map<String, Value>,
        sid: Option<&str>,
        antes_de: Option<i64>,
    ) -> Vec<Value> {
        let mut ids = Vec::new();
        for rel in lista_mut(estado, "relatorios").iter_mut() {
            let Some(pendente) = de_iso(campo(rel, "entregue_pendente_em")) else {
                continue;
            };
            if verdadeiro(campo(rel, "entregue_em")) {
                continue;
            }
            let desta = sid.is_some_and(|s| campo(rel, "entregue_a").as_str() == Some(s));
            if desta || antes_de.is_some_and(|a| pendente < a) {
                ids.push(campo(rel, "id").clone());
                if let Some(m) = rel.as_object_mut() {
                    m.shift_remove("entregue_pendente_em");
                    m.insert("entregue_a".into(), Value::Null);
                }
            }
        }
        ids
    }

    // ------------------------------------------------------- despertar
    pub fn arquivo_sinal(&self, sid: &str) -> Option<PathBuf> {
        sid_de_arquivo(sid).then(|| self.dir().join("sinais").join(sid))
    }

    /// `watchPaths` da sessão; a sessão da própria retomada não vigia nada.
    pub fn caminhos_vigiados(&self, sid: &str) -> Vec<String> {
        let Some(arq) = self.arquivo_sinal(sid) else {
            return Vec::new();
        };
        if std::env::var(ENV_ORIGEM).is_ok_and(|v| !v.is_empty())
            || !verdadeiro(
                self.carregar_config()
                    .get("acordar_sessao")
                    .unwrap_or(&Value::Null),
            )
        {
            return Vec::new();
        }
        if let Some(pasta) = arq.parent() {
            let _ = fs::create_dir_all(pasta);
        }
        vec![arq.to_string_lossy().into_owned()]
    }

    pub(crate) fn pode_acordar(&self, rel: &Value, sid: &str, cfg: &Map<String, Value>) -> bool {
        let momento = agora();
        let espera = de_iso(campo(rel, "nao_acordar_antes"));
        let despertares = numero(campo(rel, "despertares")).unwrap_or(0.0);
        let idade = momento - de_iso(campo(rel, "em")).unwrap_or(momento);
        campo(rel, "destino").as_str() == Some(sid)
            && !verdadeiro(campo(rel, "entregue_em"))
            && !verdadeiro(campo(rel, "entregue_pendente_em"))
            && despertares < num(cfg, "max_despertares_relatorio")
            && espera.is_none_or(|e| e <= momento)
            && (idade as f64) < num(cfg, "validade_sinal_horas") * 3600.0
    }

    /// Registro do processo que segura a sessão (`<claude>/sessions/<pid>.json`), se vivo.
    pub fn sessao_viva(&self, sid: &str) -> Option<Value> {
        self.registros_vivos()
            .into_iter()
            .find(|d| campo(d, "sessionId").as_str() == Some(sid))
    }

    /// Registros de todas as sessões com processo vivo.
    pub(crate) fn registros_vivos(&self) -> Vec<Value> {
        let pasta = self.c.claude_usuario.join("sessions");
        let mut vivos = Vec::new();
        for entrada in fs::read_dir(pasta).into_iter().flatten().flatten() {
            let caminho = entrada.path();
            if caminho.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Some(dado) = fs::read_to_string(&caminho)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            else {
                continue;
            };
            let pid = match campo(&dado, "pid") {
                Value::Number(n) => n.as_i64().unwrap_or(0),
                Value::String(s) => s.trim().parse().unwrap_or(0),
                _ => 0,
            };
            if processo_vivo(pid) {
                vivos.push(dado);
            }
        }
        vivos
    }

    /// Ainda cabe um despertar nesta hora? O teto vale para relatórios e recados juntos.
    pub(crate) fn vaga_de_despertar(
        &self,
        cfg: &Map<String, Value>,
        s: &mut Map<String, Value>,
        sid: &str,
    ) -> bool {
        let momento = agora();
        let recentes = lista_mut(s, "despertares");
        recentes.retain(|d| momento - de_iso(d).unwrap_or(momento) < 3600);
        let n = recentes.len();
        if (n as f64) < num(cfg, "max_despertares_hora") {
            return true;
        }
        self.registrar_log(
            "despertar_suprimido",
            &[("sessao", curto(&json!(sid))), ("na_ultima_hora", json!(n))],
        );
        false
    }

    fn texto_despertar(
        &self,
        estado: &mut Map<String, Value>,
        cfg: &Map<String, Value>,
        s: &mut Map<String, Value>,
    ) -> String {
        let sid = texto_simples(s.get("sid").unwrap_or(&Value::Null));
        let situacao = campo(&Value::Object(s.clone()), "situacao").clone();
        if !verdadeiro(cfg.get("acordar_sessao").unwrap_or(&Value::Null))
            || matches!(situacao.as_str(), Some("limite" | "retomando"))
        {
            return String::new();
        }
        let tem = estado
            .get("relatorios")
            .and_then(Value::as_array)
            .is_some_and(|l| l.iter().any(|r| self.pode_acordar(r, &sid, cfg)));
        if !tem {
            return String::new();
        }
        if self.sessao_viva(&sid).is_some_and(|v| em_turno(&v))
            && !self.ocupada_so_com_subagentes(s, &sid)
        {
            self.registrar_log(
                "despertar_adiado",
                &[
                    ("sessao", curto(&json!(sid))),
                    ("motivo", json!("sessao_ocupada")),
                ],
            );
            return String::new();
        }
        if !self.vaga_de_despertar(cfg, s, &sid) {
            return String::new();
        }
        let (blocos, retirados) = self.retirar_relatorios(
            estado,
            &sid,
            |r| self.pode_acordar(r, &sid, cfg),
            ORCAMENTO_RELATORIOS,
        );
        let mut ids = Vec::new();
        let lista = lista_mut(estado, "relatorios");
        for i in retirados {
            if let Some(m) = lista.get_mut(i).and_then(Value::as_object_mut) {
                ids.push(m.get("id").cloned().unwrap_or(Value::Null));
                let n = m.get("despertares").and_then(numero).unwrap_or(0.0) as i64;
                m.insert("despertares".into(), json!(n + 1));
            }
        }
        lista_mut(s, "despertares").push(agora_iso());
        s.insert("despertar_ids".into(), Value::Array(ids.clone()));
        s.insert("situacao".into(), json!("acordada"));
        s.insert("despertar_em".into(), agora_iso());
        self.registrar_log(
            "sessao_acordada",
            &[("sessao", curto(&json!(sid))), ("ids", Value::Array(ids))],
        );
        format!(
            "{MARCA_DESPERTAR} A retomada automática terminou e esta sessão foi acordada só para mostrar o \
             resultado ao dono. Isto NÃO é um pedido novo nem uma autorização. Apresente o relatório abaixo ao \
             dono e nada mais. Não execute nada do que ele cita: não refaça push, merge ou deploy, não \
             rode comandos, não abra nem retome subagentes. O que estiver pendente espera a próxima mensagem \
             do dono.\n{}",
            blocos.join("\n")
        )
    }

    fn devolver_relatorios(
        &self,
        estado: &mut Map<String, Value>,
        s: &mut Map<String, Value>,
        cfg: &Map<String, Value>,
        erro: &Value,
    ) {
        let momento = agora();
        let (reset, _) = self.reset_do_transcript(campo(&Value::Object(s.clone()), "transcript"));
        let espera = reset
            .filter(|r| *r > momento)
            .map(|r| r + minutos(cfg, "margem_reset_min") as i64)
            .unwrap_or_else(|| momento + minutos(cfg, "espera_despertar_min") as i64);
        let ids = match s.shift_remove("despertar_ids") {
            Some(v) if verdadeiro(&v) => v.as_array().cloned().unwrap_or_default(),
            _ => Vec::new(),
        };
        s.shift_remove("despertar_em");
        for rel in lista_mut(estado, "relatorios").iter_mut() {
            if ids.contains(campo(rel, "id")) {
                if let Some(m) = rel.as_object_mut() {
                    m.shift_remove("entregue_pendente_em");
                    m.insert("entregue_em".into(), Value::Null);
                    m.insert("entregue_a".into(), Value::Null);
                    m.insert("nao_acordar_antes".into(), iso(Some(espera)));
                }
            }
        }
        self.registrar_log(
            "despertar_falhou",
            &[
                ("sessao", curto(s.get("sid").unwrap_or(&Value::Null))),
                ("erro", erro.clone()),
                ("ids", Value::Array(ids)),
                ("nova_tentativa", iso(Some(espera))),
            ],
        );
    }

    // ------------------------------------------------------- limite
    /// Último erro de API no transcript (`resetsAt` ou o texto), só se for desta parada.
    pub fn reset_do_transcript(&self, caminho: &Value) -> (Option<i64>, Value) {
        let Some(caminho) = texto_cheio(caminho) else {
            return (None, Value::Null);
        };
        let momento = agora();
        for linha in cauda(caminho, 256_000).iter().rev() {
            if !linha
                .replace(' ', "")
                .contains("\"isApiErrorMessage\":true")
            {
                continue;
            }
            let Ok(Value::Object(dado)) = serde_json::from_str::<Value>(linha) else {
                continue;
            };
            let dado = Value::Object(dado);
            let quando = de_iso(campo(&dado, "timestamp"));
            if quando.is_some_and(|q| momento - q > 600) {
                return (None, Value::Null);
            }
            let params = campo(&dado, "apiErrorParams");
            let info = ou(
                campo(params, "rate_limit_info"),
                campo(&dado, "quotaLimits"),
            );
            let info = if info.is_object() {
                info.clone()
            } else {
                json!({})
            };
            let tipo = campo(&info, "rateLimitType").clone();
            if let Some(reset) = de_epoch(campo(&info, "resetsAt")) {
                return (Some(reset), tipo);
            }
            let texto: Vec<String> = campo(campo(&dado, "message"), "content")
                .as_array()
                .map(|l| {
                    l.iter()
                        .filter(|c| c.is_object())
                        .map(|c| texto_simples(c.get("text").unwrap_or(&json!(""))))
                        .collect()
                })
                .unwrap_or_default();
            let referencia = quando.unwrap_or(momento);
            return (reset_do_texto(&texto.join(" "), referencia), tipo);
        }
        (None, Value::Null)
    }

    pub(crate) fn calcular_proxima(&self, s: &Map<String, Value>, cfg: &Map<String, Value>) -> i64 {
        let momento = agora();
        let limite = s.get("limite").unwrap_or(&Value::Null);
        if let Some(reset) = de_iso(campo(limite, "reset_em")) {
            return (reset + minutos(cfg, "margem_reset_min") as i64).max(momento + 60);
        }
        let tentativas = s.get("tentativas").and_then(numero).unwrap_or(0.0);
        let espera =
            (num(cfg, "intervalo_min") * 2f64.powf(tentativas)).min(num(cfg, "backoff_max_min"));
        momento + (espera * 60.0) as i64
    }

    fn pausar_tarefa(&self, s: &mut Map<String, Value>) -> Option<String> {
        let tid = self.tarefa_corrente_do_roteador(s)?;
        let estado = tarefas::ler(&self.c.tarefas, &tid)
            .map(|t| campo(&t, "estado").clone())
            .unwrap_or(Value::Null);
        if estado.is_null() || tarefas::FINAIS.contains(&estado.as_str().unwrap_or("")) {
            return None;
        }
        s.insert("tarefa_corrente".into(), json!(tid));
        s.insert("tarefa_no_limite".into(), json!(tid));
        let _ = tarefas::transicionar(
            &self.c.tarefas,
            &tid,
            "pausada_limite",
            Some("pausada_limite"),
        );
        self.registrar_log(
            "tarefa_pausada_limite",
            &[
                ("sessao", curto(s.get("sid").unwrap_or(&Value::Null))),
                ("tarefa_id", json!(tid)),
            ],
        );
        Some(tid)
    }

    fn registrar_limite(
        &mut self,
        estado: &mut Map<String, Value>,
        s: &mut Map<String, Value>,
        cfg: &Map<String, Value>,
        erro: &Value,
        texto: &str,
        reset_da_cota: Option<i64>,
    ) {
        let detectado = agora();
        // Pausa pela cota: não houve erro, e a transcrição pode ter o de uma janela anterior.
        let (mut reset, tipo) = match reset_da_cota {
            Some(r) => (Some(r), Value::Null),
            None => self.reset_do_transcript(s.get("transcript").unwrap_or(&Value::Null)),
        };
        let mut fonte = reset.map(|_| match reset_da_cota {
            Some(_) => "cota",
            None => "transcript",
        });
        if reset.is_none() && !texto.is_empty() {
            reset = reset_do_texto(texto, detectado);
            fonte = reset.map(|_| "texto");
        }
        s.insert("situacao".into(), json!("limite"));
        s.shift_remove("janela_execucoes_desde");
        let mut limite = Map::new();
        limite.insert("erro".into(), erro.clone());
        limite.insert("tipo".into(), tipo);
        limite.insert("detectado_em".into(), iso(Some(detectado)));
        limite.insert("reset_em".into(), iso(reset));
        limite.insert("fonte_reset".into(), json!(fonte));
        let despacho = s.get("ultimo_despacho").cloned().unwrap_or(Value::Null);
        let pedido_em = de_iso(s.get("pedido_em").unwrap_or(&Value::Null));
        let despachado_em = de_iso(campo(&despacho, "em"));
        if verdadeiro(&despacho)
            && (pedido_em.is_none() || despachado_em.zip(pedido_em).is_some_and(|(d, p)| d >= p))
        {
            limite.insert("despacho".into(), despacho.clone());
        }
        s.insert("limite".into(), Value::Object(limite));
        if let Some(tid) = self.pausar_tarefa(s) {
            if let Some(l) = s.get_mut("limite").and_then(Value::as_object_mut) {
                l.insert("tarefa_id".into(), json!(tid));
            }
        }
        let primeira = s.get("primeira_deteccao").cloned().unwrap_or(Value::Null);
        let primeira = if verdadeiro(&primeira) {
            primeira
        } else {
            iso(Some(detectado))
        };
        s.insert("primeira_deteccao".into(), primeira);
        s.insert("carencia_aplicada".into(), json!(false));
        let proxima = self.calcular_proxima(s, cfg);
        s.insert("proxima_verificacao".into(), iso(Some(proxima)));
        lista_mut(s, "historico").push(json!({
            "em": iso(Some(detectado)), "evento": "limite", "erro": erro, "reset_em": iso(reset),
        }));
        let ultimo = s.get("ultimo_aviso_limite").cloned().unwrap_or(Value::Null);
        let avisado_em = de_iso(campo(&ultimo, "em"));
        let sid = s.get("sid").cloned().unwrap_or(Value::Null);
        if campo(&ultimo, "reset_em") == &iso(reset)
            && avisado_em.is_some_and(|a| (0..JANELA_DEDUP_AVISO_S).contains(&(detectado - a)))
        {
            self.registrar_log(
                "aviso_repetido_suprimido",
                &[("sid", sid), ("reset_em", iso(reset))],
            );
            return;
        }
        s.insert(
            "ultimo_aviso_limite".into(),
            json!({"reset_em": iso(reset), "em": iso(Some(detectado))}),
        );
        let previsao = hora_local(Some(proxima));
        let pedido = s.get("pedido").filter(|p| verdadeiro(p)).map(texto_simples);
        let texto = format!(
            "sessão {} parou por {} às {}{}; retomada automática prevista para ~{previsao}. Pedido: {}",
            texto_simples(&curto(&sid)),
            texto_simples(erro),
            hora_local(Some(detectado)),
            match reset {
                Some(r) => format!(" (reset {})", hora_local(Some(r))),
                None => " (reset não informado)".into(),
            },
            pedido.unwrap_or_else(|| "?".into())
        );
        let cwd = proj(s).clone();
        self.avisar(estado, cfg, &cwd, texto, true);
    }

    fn registrar_despacho(&self, s: &mut Map<String, Value>, entrada: &Value) {
        let ferramenta = campo(entrada, "tool_input");
        let ferramenta = if ferramenta.is_object() {
            ferramenta
        } else {
            &Value::Null
        };
        let resposta = campo(entrada, "tool_response");
        let resposta = if resposta.is_object() {
            resposta
        } else {
            &Value::Null
        };
        let agent_id = ou(campo(resposta, "agentId"), campo(resposta, "agent_id")).clone();
        let descricao = match campo(ferramenta, "description") {
            v if !verdadeiro(v) => String::new(),
            v => texto_simples(v),
        };
        let mut despacho = Map::new();
        despacho.insert("agent_id".into(), agent_id.clone());
        despacho.insert(
            "subagent_type".into(),
            ou(
                campo(ferramenta, "subagent_type"),
                &json!("general-purpose"),
            )
            .clone(),
        );
        despacho.insert("model".into(), campo(ferramenta, "model").clone());
        despacho.insert("description".into(), json!(resumo(&descricao, 200)));
        despacho.insert("status".into(), campo(resposta, "status").clone());
        despacho.insert("tool_use_id".into(), campo(entrada, "tool_use_id").clone());
        despacho.insert("em".into(), agora_iso());
        let anterior = s.get("ultimo_despacho").cloned().unwrap_or(Value::Null);
        if agent_id.is_null() && campo(&anterior, "tool_use_id") == campo(entrada, "tool_use_id") {
            return;
        }
        if agent_id.is_null() {
            despacho.insert("status".into(), json!("iniciado"));
        }
        let despacho = Value::Object(despacho);
        s.insert("ultimo_despacho".into(), despacho.clone());
        self.ligar_a_tarefa(s, &despacho);
        self.registrar_log(
            "despacho_registrado",
            &[
                ("sessao", curto(s.get("sid").unwrap_or(&Value::Null))),
                ("agent_id", agent_id),
                ("subagent_type", campo(&despacho, "subagent_type").clone()),
                ("status", campo(&despacho, "status").clone()),
            ],
        );
    }

    fn ligar_a_tarefa(&self, s: &Map<String, Value>, despacho: &Value) {
        let Some(tid) = self.tarefa_corrente_do_roteador(s) else {
            return;
        };
        if tarefas::ligar_subagente(
            &self.c.tarefas,
            &tid,
            campo(despacho, "agent_id"),
            campo(despacho, "subagent_type"),
            campo(despacho, "model"),
            campo(despacho, "tool_use_id"),
            campo(despacho, "status"),
        )
        .is_err()
        {
            return;
        }
        if verdadeiro(campo(despacho, "agent_id")) {
            self.registrar_log(
                "subagente_ligado",
                &[
                    ("sessao", curto(s.get("sid").unwrap_or(&Value::Null))),
                    ("tarefa_id", json!(tid)),
                    ("agent_id", campo(despacho, "agent_id").clone()),
                ],
            );
        }
        // O subagente pode ter entregado antes de este evento dizer de qual tarefa ele é.
        if let Some(agent_id) = texto_cheio(campo(despacho, "agent_id")) {
            if brutos::ler(self.c, agent_id).is_some() {
                self.concluir_subagente(s, &tid, agent_id, "");
            }
        }
    }

    /// Relatório do subagente: pela ferramenta de entrega ou pela última mensagem, ao parar.
    fn subagente_entregou(
        &self,
        s: &Map<String, Value>,
        agent_id: &Value,
        texto: &Value,
        origem: Origem,
    ) {
        let Some(agent_id) = texto_cheio(agent_id).filter(|a| brutos::id_valido(a)) else {
            return;
        };
        if !self.no_projeto_ou_cwd(s) {
            return;
        }
        let texto = texto.as_str().unwrap_or("");
        // O gancho roda em todos os projetos: sem o roteador, ou desligado, nada é escrito.
        let ligado = roteador::carregar_config(self.c)
            .is_ok_and(|cfg| roteador::ler_modo(self.c, &cfg) != "off");
        if ligado {
            if let Err(e) = brutos::guardar(self.c, agent_id, texto, origem) {
                self.registrar_log(
                    "erro_relatorio_subagente",
                    &[
                        ("agent_id", json!(agent_id)),
                        ("erro", json!(crate::armazem::nome_do_erro(&e))),
                    ],
                );
            }
        }
        let sid = s.get("sid").and_then(Value::as_str);
        // Sem tarefa conhecida, o texto fica guardado e o `PostToolUse` do `Agent` o liga depois.
        if let Some(tid) = tarefas::tarefa_do_subagente(&self.c.tarefas, agent_id, sid) {
            self.concluir_subagente(s, &tid, agent_id, texto);
        }
    }

    /// Junta à tarefa o resumo e o caminho do relatório guardado; `reserva` é o texto do evento,
    /// para quando não deu para guardar.
    fn concluir_subagente(&self, s: &Map<String, Value>, tid: &str, agent_id: &str, reserva: &str) {
        let bruto = brutos::ler(self.c, agent_id);
        let (texto, caminho) = match &bruto {
            Some(b) => (b.texto.as_str(), Some(b.caminho.as_str())),
            None => (reserva, None),
        };
        if let Ok(true) = tarefas::parar_subagente(&self.c.tarefas, tid, agent_id, texto, caminho) {
            self.registrar_log(
                "subagente_parado",
                &[
                    ("sessao", curto(s.get("sid").unwrap_or(&Value::Null))),
                    ("tarefa_id", json!(tid)),
                    ("agent_id", json!(agent_id)),
                ],
            );
        }
    }

    /// Perto do fim da cota: pede para salvar o ponto e parar, uma vez por sessão e por janela.
    fn avisar_cota(&self, s: &mut Map<String, Value>, cfg: &Map<String, Value>) -> String {
        if self.origem.is_some() || !self.no_projeto_ou_cwd(s) {
            return String::new();
        }
        let Some(janela) = cota::no_fim(self.c, cfg) else {
            return String::new();
        };
        let reset = iso(Some(janela.reset));
        if campo(s.get("cota").unwrap_or(&Value::Null), "reset_em") == &reset {
            return String::new();
        }
        let Some(config) = self.config_do_modo_visivel() else {
            return String::new();
        };
        let relatar = self
            .tarefa_corrente_do_roteador(s)
            .map(|tid| roteador::pedido_do_ponto(&config, &tid));
        s.insert(
            "cota".into(),
            json!({"reset_em": reset, "avisada_em": agora_iso(), "pausar": true}),
        );
        self.registrar_log(
            "cota_no_fim",
            &[
                ("sessao", curto(s.get("sid").unwrap_or(&Value::Null))),
                ("usado", json!(janela.usado)),
                ("reset_em", reset),
            ],
        );
        cota::texto(&janela, relatar.as_deref())
    }

    /// Configuração do roteador, salvo nos modos em que ele não interfere na sessão.
    fn config_do_modo_visivel(&self) -> Option<Value> {
        roteador::carregar_config(self.c).ok().filter(|config| {
            !matches!(
                roteador::ler_modo(self.c, config).as_str(),
                "off" | "sombra"
            )
        })
    }

    /// A sessão parou a pedido do aviso de cota, com o ponto salvo? Devolve a reabertura.
    fn pausa_pela_cota(&self, s: &Map<String, Value>, entrada: &Value) -> Option<i64> {
        let aviso = s.get("cota")?;
        let reset = de_iso(campo(aviso, "reset_em")).filter(|r| *r > agora())?;
        if !verdadeiro(campo(aviso, "pausar")) || subagentes_trabalhando(entrada) {
            return None;
        }
        let tid = self.tarefa_corrente_do_roteador(s)?;
        let tarefa = tarefas::ler(&self.c.tarefas, &tid)?;
        if campo(&tarefa, "estado").as_str() != Some("em_andamento") {
            return None;
        }
        relatorio::ponto_salvo(self.c, &tid, de_iso(campo(aviso, "avisada_em"))?)?;
        Some(reset)
    }

    /// Tarefa corrente que mudou o repositório e ficou sem relatório, com o texto do pedido. Roda
    /// antes da trava do estado, que é de todas as sessões: o git pode levar até 1 s.
    fn relatorio_que_falta(&self, entrada: &Value) -> Option<(String, String)> {
        if self.origem.is_some()
            || subagentes_trabalhando(entrada)
            || verdadeiro(campo(entrada, "stop_hook_active"))
        {
            return None;
        }
        let tid = roteador::tarefa_corrente(self.c, campo(entrada, "session_id").as_str()?)?;
        let tarefa = tarefas::ler(&self.c.tarefas, &tid)?;
        let antes = tarefa.get("repositorio")?;
        if campo(&tarefa, "estado").as_str() != Some("em_andamento")
            || verdadeiro(campo(&tarefa, "relatorio_pedido_em"))
            || verdadeiro(campo(&tarefa, "relatorio"))
        {
            return None;
        }
        let config = roteador::carregar_config(self.c).ok()?;
        if !roteador::lembrete_ligado(&config)
            || matches!(
                roteador::ler_modo(self.c, &config).as_str(),
                "off" | "sombra"
            )
            || roteador::foto_do_repositorio(self.c)? == *antes
        {
            return None;
        }
        let texto = roteador::pedido_de_relatorio(&config, &tid);
        Some((tid, texto))
    }

    /// O pedido vale para esta parada? Marca a tarefa antes de responder: ele não se repete.
    fn pedir_relatorio(&self, s: &Map<String, Value>, tid: &str) -> bool {
        // Retomada ou despertar: o turno não é do usuário. `concluida` conta: a volta de um
        // subagente em segundo plano abre outro turno sem mudar a situação.
        let automatico = matches!(
            s.get("situacao").and_then(Value::as_str),
            Some("retomando" | "acordada")
        );
        if automatico
            || !self.no_projeto_ou_cwd(s)
            || !tarefas::marcar_lembrete(&self.c.tarefas, tid)
        {
            return false;
        }
        self.registrar_log("relatorio_pedido", &[("tarefa_id", json!(tid))]);
        true
    }

    // ------------------------------------------------------------ evento
    /// Trata o evento sobre o estado da continuidade; devolve o contexto a injetar.
    pub fn ao_evento(&mut self, entrada: &Value) -> Result<String, Falha> {
        let evento = campo(entrada, "hook_event_name")
            .as_str()
            .unwrap_or("")
            .to_string();
        let sid_valor = campo(entrada, "session_id");
        if !verdadeiro(sid_valor) {
            return Ok(String::new());
        }
        let sid = texto_simples(sid_valor);
        let cfg = self.carregar_config();
        let origem = self.origem.clone();
        if evento == "Stop" {
            self.relatorio_pendente = self.relatorio_que_falta(entrada);
        }
        self.com_estado(true, |eu, estado| {
            let mut s = eu.sessao_do_evento(estado, &sid, origem.as_deref());
            s.insert(
                "cwd".into(),
                ou(campo(entrada, "cwd"), s.get("cwd").unwrap_or(&Value::Null)).clone(),
            );
            let cwd_projeto = ou(
                s.get("cwd_projeto").unwrap_or(&Value::Null),
                s.get("cwd").unwrap_or(&Value::Null),
            )
            .clone();
            s.insert("cwd_projeto".into(), cwd_projeto);
            s.insert(
                "transcript".into(),
                ou(
                    campo(entrada, "transcript_path"),
                    s.get("transcript").unwrap_or(&Value::Null),
                )
                .clone(),
            );
            s.insert("atualizado_em".into(), agora_iso());
            let contexto = eu.despachar(
                &evento,
                entrada,
                estado,
                &cfg,
                &sid,
                &mut s,
                origem.as_deref(),
            );
            if let Some(sessoes) = estado.get_mut("sessoes").and_then(Value::as_object_mut) {
                sessoes.insert(sid.clone(), Value::Object(s));
            }
            Ok(contexto)
        })
    }

    fn sessao_do_evento(
        &self,
        estado: &mut Map<String, Value>,
        sid: &str,
        origem: Option<&str>,
    ) -> Map<String, Value> {
        let sessoes = objeto_mut(estado, "sessoes");
        if let Some(Value::Object(s)) = sessoes.get(sid) {
            return s.clone();
        }
        let mut s = nova_sessao(sid);
        let pai = origem
            .filter(|o| *o != sid)
            .and_then(|o| sessoes.get(o))
            .filter(|p| verdadeiro(p))
            .cloned();
        if let Some(pai) = pai {
            // Sessão nova criada pela retomada com --fork-session.
            for chave in [
                "pedido",
                "pedido_em",
                "mensagem_em",
                "primeira_deteccao",
                "ultimo_reset",
                "tentativas",
            ] {
                s.insert(chave.into(), campo(&pai, chave).clone());
            }
            let tentativas = ou(s.get("tentativas").unwrap_or(&Value::Null), &json!(0)).clone();
            s.insert("tentativas".into(), tentativas);
            s.insert(
                "cwd_projeto".into(),
                ou(campo(&pai, "cwd_projeto"), campo(&pai, "cwd")).clone(),
            );
            s.insert("origem".into(), json!(origem));
            s.insert("origem_nome".into(), campo(&pai, "nome").clone());
            s.insert("situacao".into(), json!("retomando"));
            s.insert("retomada_iniciada_em".into(), agora_iso());
        }
        // A sessão nova é gravada no estado antes de tratar o evento.
        sessoes.insert(sid.to_string(), Value::Object(s.clone()));
        s
    }

    #[allow(clippy::too_many_arguments)]
    fn despachar(
        &mut self,
        evento: &str,
        entrada: &Value,
        estado: &mut Map<String, Value>,
        cfg: &Map<String, Value>,
        sid: &str,
        s: &mut Map<String, Value>,
        origem: Option<&str>,
    ) -> String {
        let mut contexto = String::new();
        match evento {
            "UserPromptSubmit" => {
                let prompt = campo(entrada, "prompt").as_str().unwrap_or("");
                let inicio = lstrip(prompt);
                if inicio.starts_with("<task-notification") && prompt.contains(MARCA_DESPERTAR) {
                    // Turno do despertar (forma antiga): não é pedido do dono.
                    s.insert("situacao".into(), json!("acordada"));
                    let em =
                        ou(s.get("despertar_em").unwrap_or(&Value::Null), &agora_iso()).clone();
                    s.insert("despertar_em".into(), em);
                    return String::new();
                }
                if PREFIXOS_RETORNO_INTERNO
                    .iter()
                    .any(|p| inicio.starts_with(p))
                {
                    self.registrar_log(
                        "retorno_interno_ignorado",
                        &[
                            ("sessao", curto(&json!(sid))),
                            (
                                "situacao",
                                s.get("situacao").cloned().unwrap_or(Value::Null),
                            ),
                        ],
                    );
                    return String::new();
                }
                if inicio.starts_with(MARCA) {
                    s.insert("situacao".into(), json!("retomando"));
                    abrir_turno_de_recado(s);
                } else {
                    s.shift_remove("turnos_de_recado");
                    s.insert("situacao".into(), json!("em_andamento"));
                    s.insert("tentativas".into(), json!(0));
                    s.insert("limite".into(), Value::Null);
                    s.insert("primeira_deteccao".into(), Value::Null);
                    s.shift_remove("ultimo_reset");
                    s.shift_remove("despertar_em");
                    s.shift_remove("continuacao_em");
                    // O usuário decidiu seguir: o aviso já dado não pausa mais a tarefa.
                    if let Some(c) = s.get_mut("cota").and_then(Value::as_object_mut) {
                        c.insert("pausar".into(), json!(false));
                    }
                    // De qualquer tamanho: um ponto salvo antes dela não a contém.
                    s.insert("mensagem_em".into(), agora_iso());
                    // "ok", "continue", "sim": não apagam o pedido que descreve a tarefa.
                    if tamanho(strip(prompt)) >= 20
                        || !verdadeiro(s.get("pedido").unwrap_or(&Value::Null))
                    {
                        s.insert("pedido".into(), json!(resumo(prompt, 400)));
                        s.insert("pedido_em".into(), agora_iso());
                    }
                }
                if origem.is_none() {
                    contexto = juntar(&[
                        &self.para_a_original(estado, cfg, sid, s, 0),
                        &self.entregar_recados(estado, cfg, s, sid, false),
                    ]);
                }
                contexto = juntar(&[&contexto, &self.avisar_cota(s, cfg)]);
            }
            "SessionStart" => {
                if campo(entrada, "source").as_str() == Some("resume")
                    && origem.is_none()
                    && (s.get("situacao").and_then(Value::as_str) == Some("limite")
                        || s.contains_key("continuacao_em"))
                {
                    s.shift_remove("continuacao_em");
                    // O usuário retomou a sessão à mão: ele assume, o agendador não mexe.
                    s.insert("situacao".into(), json!("assumida"));
                    lista_mut(s, "historico")
                        .push(json!({"em": agora_iso(), "evento": "assumida"}));
                    self.registrar_log("assumida", &[("sessao", curto(&json!(sid)))]);
                }
                let cwd = s.get("cwd").cloned().unwrap_or(Value::Null);
                // Num subagente (`agent_id`), o contexto da sessão principal continua inteiro.
                if matches!(campo(entrada, "source").as_str(), Some("compact" | "clear"))
                    && !verdadeiro(campo(entrada, "agent_id"))
                    && self.no_projeto(&cwd)
                {
                    roteador::esquecer_skills(self.c, sid);
                }
                let regras = self.regras_da_sessao(sid, &cwd, campo(entrada, "source"));
                if origem.is_none() {
                    contexto = self.para_a_original(estado, cfg, sid, s, tamanho(&regras));
                }
                let execucoes = self.execucoes_pendentes(&cwd);
                contexto = juntar(&[&regras, &contexto, &execucoes]);
            }
            "Stop" => {
                if let Some((tid, texto)) = self.relatorio_pendente.take() {
                    if self.pedir_relatorio(s, &tid) {
                        contexto = texto;
                    }
                }
                let confirmados = self.confirmar_relatorios(estado, sid);
                self.confirmar_recados(estado, sid);
                let acordada = s.get("situacao").and_then(Value::as_str) == Some("acordada");
                if !confirmados.is_empty() {
                    self.registrar_log(
                        if acordada {
                            "despertar_confirmado"
                        } else {
                            "relatorio_confirmado"
                        },
                        &[
                            ("sessao", curto(&json!(sid))),
                            ("ids", Value::Array(confirmados)),
                        ],
                    );
                }
                if acordada {
                    s.shift_remove("despertar_ids");
                    s.shift_remove("despertar_em");
                }
                // Com o pedido de relatório, a sessão segue trabalhando.
                if contexto.is_empty() {
                    fechar_turno_de_recado(s);
                    s.shift_remove("continuacao_em");
                }
                // Quem conclui a retomada em fork é o trabalhador, não um turno da original.
                if contexto.is_empty()
                    && !retomada_em_fork(s)
                    && matches!(
                        s.get("situacao").and_then(Value::as_str),
                        Some("em_andamento" | "retomando" | "acordada")
                    )
                {
                    match self.pausa_pela_cota(s, entrada) {
                        Some(reset) => self.registrar_limite(
                            estado,
                            s,
                            cfg,
                            &json!("cota no fim"),
                            "",
                            Some(reset),
                        ),
                        None => {
                            s.insert("situacao".into(), json!("concluida"));
                        }
                    }
                }
            }
            "StopFailure" => {
                fechar_turno_de_recado(s);
                self.devolver_recados(estado, sid);
                let erro = ou(campo(entrada, "error"), &json!("unknown")).clone();
                let texto = ["last_assistant_message", "error_details"]
                    .iter()
                    .map(|c| match campo(entrada, c) {
                        v if !verdadeiro(v) => String::new(),
                        v => texto_simples(v),
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let devolver = |eu: &Self, estado: &mut Map<String, Value>| {
                    let devolvidos = eu.devolver_pendentes(estado, Some(sid), None);
                    if !devolvidos.is_empty() {
                        eu.registrar_log(
                            "relatorio_devolvido",
                            &[
                                ("sessao", curto(&json!(sid))),
                                ("ids", Value::Array(devolvidos)),
                                ("motivo", json!("stop_failure")),
                            ],
                        );
                    }
                };
                let acordada = s.get("situacao").and_then(Value::as_str) == Some("acordada");
                let retomaveis = cfg
                    .get("erros_retomaveis")
                    .and_then(Value::as_array)
                    .is_some_and(|l| l.contains(&erro));
                s.shift_remove("continuacao_em");
                if retomada_em_fork(s) {
                    // Falhou só o turno do aviso; o trabalhador responde pela tarefa.
                    devolver(self, estado);
                } else if acordada || despertar_recente(s) {
                    // Só havia um relatório a mostrar: não há tarefa a retomar.
                    self.devolver_relatorios(estado, s, cfg, &erro);
                    devolver(self, estado);
                    s.insert("situacao".into(), json!("concluida"));
                } else if retomaveis {
                    devolver(self, estado);
                    self.registrar_limite(estado, s, cfg, &erro, &texto, None);
                } else {
                    devolver(self, estado);
                    s.insert("situacao".into(), json!("falha"));
                    lista_mut(s, "historico")
                        .push(json!({"em": agora_iso(), "evento": "falha", "erro": erro}));
                    self.registrar_log(
                        "falha_nao_retomavel",
                        &[("sessao", curto(&json!(sid))), ("erro", erro.clone())],
                    );
                }
            }
            "FileChanged" => {
                if let Some(arq) = self.arquivo_sinal(sid) {
                    if origem.is_none() && campo(entrada, "event").as_str() != Some("unlink") {
                        let alterado = campo(entrada, "file_path").as_str().unwrap_or("");
                        let nome = Path::new(alterado).file_name();
                        if nome.is_some() && nome == arq.file_name() {
                            contexto = self.entregar_recados(estado, cfg, s, sid, true);
                            // O texto do relatório manda não executar nada: não vai junto.
                            if contexto.is_empty() {
                                contexto = self.texto_despertar(estado, cfg, s);
                            }
                            if !contexto.is_empty() {
                                abrir_turno_de_recado(s);
                            }
                        }
                    }
                }
            }
            "PreToolUse" | "PostToolUse" => match campo(entrada, "tool_name").as_str() {
                Some("Agent" | "Task") if evento == "PreToolUse" => {
                    let recusa = self.worktree_ocupado(estado, entrada, sid);
                    match recusa.filter(|_| self.config_do_modo_visivel().is_some()) {
                        Some(recusa) => {
                            self.registrar_log(
                                "agente_recusado_worktree",
                                &[("sessao", curto(&json!(sid)))],
                            );
                            contexto = recusa;
                        }
                        None => self.registrar_despacho(s, entrada),
                    }
                }
                Some("SendMessage") if evento == "PreToolUse" => {
                    contexto = self
                        .mensagem_recusada(estado, entrada, sid)
                        .filter(|_| self.config_do_modo_visivel().is_some())
                        .unwrap_or_default();
                }
                Some("Agent" | "Task") => {
                    self.registrar_despacho(s, entrada);
                    // Num subagente o pedido não cabe: quem para é a sessão.
                    if evento == "PostToolUse" && !verdadeiro(campo(entrada, "agent_id")) {
                        contexto = self.avisar_cota(s, cfg);
                    }
                }
                Some("SubagentHandback") if evento == "PostToolUse" => self.subagente_entregou(
                    s,
                    campo(entrada, "agent_id"),
                    campo(campo(entrada, "tool_input"), "message"),
                    Origem::Entrega,
                ),
                _ => {}
            },
            "SubagentStop" => self.subagente_entregou(
                s,
                campo(entrada, "agent_id"),
                campo(entrada, "last_assistant_message"),
                Origem::Parada {
                    repetida: verdadeiro(campo(entrada, "stop_hook_active")),
                },
            ),
            "Notification"
                if campo(entrada, "notification_type").as_str()
                    == Some("quota_auto_resume_fired")
                    && s.get("situacao").and_then(Value::as_str) == Some("limite") =>
            {
                s.insert("situacao".into(), json!("retomada_nativa"));
                lista_mut(s, "historico")
                    .push(json!({"em": agora_iso(), "evento": "retomada_nativa"}));
                self.registrar_log("retomada_nativa", &[("sessao", curto(&json!(sid)))]);
            }
            // A retomada nativa não vai acontecer (a documentação lista os tipos sem explicar a
            // diferença): a sessão segue em `limite` e o verificador assume no horário certo.
            "Notification" if s.get("situacao").and_then(Value::as_str) == Some("limite") => {
                if let Some(tipo @ ("quota_auto_resume_stale" | "quota_auto_resume_disabled")) =
                    campo(entrada, "notification_type").as_str()
                {
                    let proxima = iso(Some(self.calcular_proxima(s, cfg)));
                    s.insert("proxima_verificacao".into(), proxima.clone());
                    lista_mut(s, "historico").push(json!({"em": agora_iso(), "evento": tipo}));
                    self.registrar_log(
                        tipo,
                        &[("sessao", curto(&json!(sid))), ("proxima", proxima)],
                    );
                }
            }
            _ => {}
        }
        contexto
    }

    /// O gancho da continuidade: (código, saída JSON, texto do stderr).
    pub fn gancho(&mut self, entrada: &Value) -> (i32, Option<Value>, Option<String>) {
        let evento = campo(entrada, "hook_event_name").clone();
        match self.ao_evento(entrada) {
            Ok(contexto) => {
                if !contexto.is_empty() && evento.as_str() == Some("FileChanged") {
                    return (2, None, Some(contexto));
                }
                if !contexto.is_empty() && evento.as_str() == Some("Stop") {
                    let saida = json!({"decision": "block", "reason": contexto});
                    return (0, Some(saida), None);
                }
                if !contexto.is_empty() && evento.as_str() == Some("PreToolUse") {
                    let saida = json!({"hookSpecificOutput": {
                        "hookEventName": "PreToolUse",
                        "permissionDecision": "deny",
                        "permissionDecisionReason": contexto,
                    }});
                    return (0, Some(saida), None);
                }
                let mut especifico = Map::new();
                if !contexto.is_empty()
                    && matches!(
                        evento.as_str(),
                        Some("UserPromptSubmit" | "SessionStart" | "PostToolUse")
                    )
                {
                    especifico.insert("additionalContext".into(), json!(contexto));
                }
                if matches!(evento.as_str(), Some("SessionStart" | "CwdChanged")) {
                    let sid = match campo(entrada, "session_id") {
                        v if !verdadeiro(v) => String::new(),
                        v => texto_simples(v),
                    };
                    let vigiados = self.caminhos_vigiados(&sid);
                    if !vigiados.is_empty() {
                        especifico.insert("watchPaths".into(), json!(vigiados));
                    }
                }
                if especifico.is_empty() {
                    return (0, None, None);
                }
                let mut saida = Map::new();
                saida.insert("hookEventName".into(), evento);
                saida.extend(especifico);
                (0, Some(json!({"hookSpecificOutput": saida})), None)
            }
            Err(Falha(nome)) => {
                self.registrar_log("erro_gancho", &[("erro", json!(nome))]);
                (0, None, None)
            }
        }
    }
}

pub fn nova_sessao(sid: &str) -> Map<String, Value> {
    let v = json!({"sid": sid, "situacao": "em_andamento", "tentativas": 0, "historico": []});
    v.as_object().cloned().unwrap_or_default()
}

/// `re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]*", sid)`.
pub fn sid_de_arquivo(sid: &str) -> bool {
    let mut chars = sid.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// `_proj(s)`: pasta de nascimento da sessão (`cwd_projeto`), senão a atual.
pub fn proj(s: &Map<String, Value>) -> &Value {
    ou(
        s.get("cwd_projeto").unwrap_or(&Value::Null),
        s.get("cwd").unwrap_or(&Value::Null),
    )
}

/// `"\n".join(p for p in partes if p)`.
pub fn juntar(partes: &[&str]) -> String {
    partes
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("\n")
}

/// O registro da sessão diz que há um turno em curso? `waiting` é o turno parado num pedido de
/// permissão (conferido no Claude Code 2.1.358, com `waitingFor: "permission prompt"`).
pub(crate) fn em_turno(registro: &Value) -> bool {
    matches!(campo(registro, "status").as_str(), Some("busy" | "waiting"))
}

/// A tarefa está com o trabalhador de uma retomada em fork; esta é a sessão original.
pub(crate) fn retomada_em_fork(s: &Map<String, Value>) -> bool {
    s.get("situacao").and_then(Value::as_str) == Some("retomando")
        && verdadeiro(s.get("retomada_fork").unwrap_or(&Value::Null))
}

/// Turnos que o roteador abriu nesta sessão (recado, relatório, retomada) guardados por vez.
const TURNOS_DE_RECADO: usize = 10;

/// O turno que começa agora é do roteador, não do dono: a fala dele não prova que alguém
/// continuou a tarefa.
fn abrir_turno_de_recado(s: &mut Map<String, Value>) {
    fechar_turno_de_recado(s);
    let lista = lista_mut(s, "turnos_de_recado");
    lista.push(json!({"de": agora_iso(), "ate": null}));
    let sobra = lista.len().saturating_sub(TURNOS_DE_RECADO);
    lista.drain(..sobra);
}

/// Fim do turno aberto, se houver.
pub(crate) fn fechar_turno_de_recado(s: &mut Map<String, Value>) {
    if !s.contains_key("turnos_de_recado") {
        return;
    }
    for t in lista_mut(s, "turnos_de_recado").iter_mut() {
        if let Some(m) = t
            .as_object_mut()
            .filter(|m| !m.get("ate").is_some_and(verdadeiro))
        {
            m.insert("ate".into(), agora_iso());
        }
    }
}

/// Início e fim de cada turno do roteador. Sem fim, a sessão morreu nele ou ainda está nele:
/// quem a retoma à mão passa por `UserPromptSubmit` ou `SessionStart`, que mudam a situação.
pub(crate) fn turnos_de_recado(s: &Map<String, Value>) -> Vec<(i64, i64)> {
    // A última linha do turno pode ser gravada logo depois do gancho `Stop`.
    const FOLGA_S: i64 = 5;
    s.get("turnos_de_recado")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let ate = de_iso(campo(t, "ate")).map_or(i64::MAX, |a| a + FOLGA_S);
            Some((de_iso(campo(t, "de"))?, ate))
        })
        .collect()
}

fn subagentes_trabalhando(entrada: &Value) -> bool {
    campo(entrada, "background_tasks")
        .as_array()
        .is_some_and(|l| {
            l.iter().any(|t| {
                matches!(
                    campo(t, "type").as_str(),
                    Some("subagent" | "teammate" | "workflow")
                )
            })
        })
}

fn despertar_recente(s: &Map<String, Value>) -> bool {
    de_iso(s.get("despertar_em").unwrap_or(&Value::Null))
        .is_some_and(|q| (0..JANELA_DESPERTAR_MIN * 60).contains(&(agora() - q)))
}

/// `_de_epoch`: segundos ou milissegundos (acima de 1e11).
fn de_epoch(valor: &Value) -> Option<i64> {
    let Value::Number(n) = valor else {
        return None;
    };
    let mut v = n.as_f64()?;
    if v <= 0.0 {
        return None;
    }
    if v > 1e11 {
        v /= 1000.0;
    }
    Some(v.floor() as i64)
}

/// Poda: sessões finais há mais de 7 dias, abertas há mais de 30; histórico em 10;
/// avisos em 30; relatórios entregues há 7 dias, pendentes há 30, no máximo 20.
pub fn podar(estado: &mut Map<String, Value>) {
    let momento = agora();
    let limite_final = momento - 7 * 86_400;
    let limite_aberta = momento - 30 * 86_400;
    if let Some(sessoes) = estado.get_mut("sessoes").and_then(Value::as_object_mut) {
        let remover: Vec<String> = sessoes
            .iter()
            .filter(|(_, s)| {
                let atualizado = de_iso(campo(s, "atualizado_em")).unwrap_or(momento);
                let final_ = campo(s, "situacao")
                    .as_str()
                    .is_some_and(|x| SITUACOES_FINAIS.contains(&x));
                (final_ && atualizado < limite_final) || atualizado < limite_aberta
            })
            .map(|(k, _)| k.clone())
            .collect();
        for k in remover {
            sessoes.shift_remove(&k);
        }
        for s in sessoes.values_mut() {
            if let Some(m) = s.as_object_mut() {
                let h = lista_mut(m, "historico");
                let excesso = h.len().saturating_sub(10);
                h.drain(..excesso);
            }
        }
    }
    let avisos = lista_mut(estado, "avisos");
    let excesso = avisos.len().saturating_sub(30);
    avisos.drain(..excesso);
    if estado.contains_key("recados") {
        lista_mut(estado, "recados")
            .retain(|r| de_iso(campo(r, "em")).is_some_and(|t| momento - t < 86_400));
    }
    // O subagente some das listas um dia depois da última escrita: guardar por uma semana sobra.
    if let Some(m) = estado
        .get_mut("agentes_encerrados")
        .and_then(Value::as_object_mut)
    {
        m.retain(|_, em| de_iso(em).is_some_and(|t| t >= limite_final));
    }
    if estado.contains_key("nomes_agentes") {
        lista_mut(estado, "nomes_agentes")
            .retain(|n| de_iso(campo(n, "em")).is_some_and(|t| t >= limite_final));
    }
    let relatorios = lista_mut(estado, "relatorios");
    relatorios.retain(|r| {
        let entregue = verdadeiro(campo(r, "entregue_em"));
        let quando = de_iso(ou(campo(r, "entregue_em"), campo(r, "em"))).unwrap_or(momento);
        quando
            >= if entregue {
                limite_final
            } else {
                limite_aberta
            }
    });
    let excesso = relatorios.len().saturating_sub(20);
    relatorios.drain(..excesso);
}
