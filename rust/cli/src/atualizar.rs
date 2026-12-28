//! Atualização automática (`roteador atualizar`): uma vez por dia procura a release nova, baixa,
//! confere a assinatura e o SHA-256, testa o pacote e o ativa para as próximas sessões.
//!
//! Tudo fica no canal, `~/.claude/roteador-plugin`, registrado no Claude Code como marketplace
//! local. Ativar é regravar `marketplace.json` apontando para outra pasta de `versoes/`; nada é
//! sobrescrito lá dentro, então a sessão aberta segue na versão em que nasceu. Plugin que vem de
//! outra pasta (repositório de desenvolvimento) só recebe o aviso, salvo `--adotar`.

use crate::armazem::{gravar_json_recuo, ler_json, travar};
use crate::caminhos::{exibir, raiz_plugin, real, Caminhos};
use crate::verificador::{localizar_claude, Executor, ExecutorReal, FalhaExecucao};
use crate::{classificador, instalar, roteador, segredos, VERSAO_MOTOR};
use roteador_nucleo::json::campo;
use serde_json::{json, Map, Value};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const REPOSITORIO: &str = "pwlimaverde/roteador-claude";
const API: &str = "https://api.github.com";
/// Chaves públicas Ed25519 aceitas no `SHA256SUMS.sig`. Para trocar a chave, a nova entra aqui
/// uma versão antes de o `release.yml` passar a assinar com ela.
const CHAVES: [&[u8]; 1] = [include_bytes!("chave-publica.bin")];
const VAR_MODO: &str = "ROTEADOR_ATUALIZACAO";
const VAR_TOKEN: &str = "ROTEADOR_GITHUB_TOKEN";
const VAR_CANAL: &str = "ROTEADOR_CANAL";
const VAR_CLAUDE: &str = "ROTEADOR_CONTINUIDADE_CLAUDE";

const MAX_PACOTE: u64 = 40 << 20;
const MAX_EXTRAIDO: u64 = 200 << 20;
const PRAZO_REDE: Duration = Duration::from_secs(120);
const TENTATIVAS_POR_DIA: i64 = 3;
const ENTRE_TENTATIVAS_S: i64 = 3600;
const PRAZO_TESTE: Duration = Duration::from_secs(30);
/// Versão desativada fica este tempo: uma sessão aberta ainda pode estar nela.
const GUARDAR_S: i64 = 14 * 86_400;

/// Pacote publicado para este sistema, se houver.
fn alvo() -> Option<&'static str> {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("x86_64-unknown-linux-musl")
    } else if cfg!(all(windows, target_arch = "x86_64")) {
        Some("x86_64-pc-windows-msvc")
    } else {
        None
    }
}

fn nome_do_binario() -> &'static str {
    if cfg!(windows) {
        "roteador.exe"
    } else {
        "roteador"
    }
}

/// `X.Y.Z` só com números: `None` para pré-lançamento ou nome estranho (vira nome de pasta).
fn versao(texto: &str) -> Option<[u64; 3]> {
    let partes: Vec<&str> = texto.split('.').collect();
    let numero = |p: &str| {
        let ok = !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
        ok.then(|| p.parse().ok()).flatten()
    };
    match partes[..] {
        [a, b, c] => Some([numero(a)?, numero(b)?, numero(c)?]),
        _ => None,
    }
}

pub fn maior(a: &str, b: &str) -> bool {
    matches!((versao(a), versao(b)), (Some(a), Some(b)) if a > b)
}

#[derive(Debug, PartialEq)]
enum Falha {
    /// Passa sozinha: tenta de novo mais tarde.
    Rede(String),
    /// GitHub recusou o acesso às releases (token inválido, ou repositório sem acesso).
    Token,
    /// Pacote alterado: descartado sem extrair.
    Assinatura(String),
    /// O pacote não passou no teste: a versão fica bloqueada.
    Pacote(String),
    /// O teste estourou o prazo: pode ser a carga da máquina, então não bloqueia.
    Demora(String),
    /// A máquina não atende a versão (Claude Code antigo, disco): não bloqueia.
    Maquina(String),
}

impl Falha {
    fn texto(&self) -> String {
        match self {
            Falha::Rede(m) => format!("sem acesso ao GitHub ({m})"),
            Falha::Token => format!(
                "o GitHub recusou o acesso às releases. Ponha um token com leitura do repositório \
                 em `{VAR_TOKEN}` no `~/.claude/roteador/.env`, ou entre com `gh auth login`"
            ),
            Falha::Assinatura(m) => format!("pacote descartado: {m}"),
            Falha::Pacote(m) => format!("o pacote não passou no teste: {m}"),
            Falha::Demora(m) => format!("o teste estourou o prazo, tento de novo depois: {m}"),
            Falha::Maquina(m) => m.clone(),
        }
    }
}

fn maquina(e: impl std::fmt::Display) -> Falha {
    Falha::Maquina(e.to_string())
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Modo {
    Automatica,
    Avisar,
    Desligada,
}

/// Só do `.env` do usuário ou do ambiente, com o arquivo na frente: um repositório clonado não
/// decide o que a máquina instala. Binário de depuração (testes) não vai à rede sem pedido.
fn modo(c: &Caminhos) -> Modo {
    let arquivo = [env_do_usuario(c)];
    let texto =
        segredos::do_arquivo(VAR_MODO, &arquivo[0]).or_else(|| segredos::valor(VAR_MODO, &arquivo));
    match texto.as_deref() {
        Some("automatica") => Modo::Automatica,
        Some("avisar") => Modo::Avisar,
        Some(_) => Modo::Desligada,
        None if cfg!(debug_assertions) => Modo::Desligada,
        None => Modo::Automatica,
    }
}

fn env_do_usuario(c: &Caminhos) -> PathBuf {
    c.claude_usuario.join("roteador").join(".env")
}

fn token(c: &Caminhos) -> Option<String> {
    segredos::valor(VAR_TOKEN, &[env_do_usuario(c)]).or_else(|| {
        let comando = ["gh", "auth", "token"].map(String::from);
        let saida = ExecutorReal
            .executar(&comando, None, &[], Duration::from_secs(10))
            .ok()?;
        let texto = String::from_utf8_lossy(&saida.stdout).trim().to_string();
        (saida.codigo == 0 && !texto.is_empty()).then_some(texto)
    })
}

// ---------------------------------------------------------------- canal
pub struct Canal {
    pasta: PathBuf,
}

impl Canal {
    /// O lançador informa a pasta em `ROTEADOR_CANAL`: o timer pode rodar sem `HOME`.
    pub fn de(c: &Caminhos) -> Canal {
        let pasta = crate::caminhos::var(VAR_CANAL)
            .filter(|p| p.join("versoes").is_dir())
            .unwrap_or_else(|| c.claude_usuario.join("roteador-plugin"));
        Canal { pasta }
    }

    fn versoes(&self) -> PathBuf {
        self.pasta.join("versoes")
    }

    fn da_versao(&self, v: &str) -> PathBuf {
        self.versoes().join(v)
    }

    fn binario(&self, v: &str) -> PathBuf {
        self.da_versao(v).join("bin").join(nome_do_binario())
    }

    fn marketplace(&self) -> PathBuf {
        self.pasta.join(".claude-plugin").join("marketplace.json")
    }

    fn lancador(&self) -> PathBuf {
        self.pasta.join("bin").join(nome_do_binario())
    }

    /// Lançador do canal, se já foi criado: é o que o agendador deve chamar.
    pub fn lancador_pronto(&self) -> Option<PathBuf> {
        Some(self.lancador()).filter(|l| self.ativa().is_some() && l.is_file())
    }

    /// Versão ativa: a que o `marketplace.json` aponta.
    fn ativa(&self) -> Option<String> {
        let m = ler_json(&self.marketplace())?;
        let fonte = m.get("plugins")?.get(0)?.get("source")?.as_str()?;
        let v = fonte.strip_prefix("./versoes/")?;
        versao(v).map(|_| v.to_string())
    }

    /// O plugin em uso vem daqui? Fora do canal, a atualização só avisa.
    fn em_uso(&self) -> bool {
        raiz_plugin().is_some_and(|r| real(&r).starts_with(real(&self.versoes())))
    }

    fn arquivo_de_estado(&self) -> PathBuf {
        self.pasta.join("estado.json")
    }

    /// Arquivo ausente vale vazio; ilegível, não: ver `recuperado`.
    fn ler(&self) -> Value {
        let arquivo = self.arquivo_de_estado();
        match ler_json(&arquivo) {
            Some(v) => v,
            None if arquivo.exists() => self.recuperado(),
            None => json!({}),
        }
    }

    /// O que dá para saber com `estado.json` ilegível. Um `--voltar` deixa em `versoes/` a
    /// versão que saiu, maior que a ativa: a maior delas segue bloqueada.
    fn recuperado(&self) -> Value {
        let ativa = self.ativa();
        let fora = fs::read_dir(self.versoes())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|i| i.file_name().into_string().ok())
            .filter(|n| versao(n).is_some() && ativa.as_deref().is_none_or(|a| maior(n, a)))
            .max_by_key(|n| versao(n));
        match fora {
            Some(v) => json!({ "bloqueada": v }),
            None => json!({}),
        }
    }

    /// Lê, altera e grava `estado.json` sob a trava curta (a de `atualizar.lock` dura o download).
    fn mudar<T>(&self, f: impl FnOnce(&mut Map<String, Value>) -> T) -> Result<T, Falha> {
        let _trava =
            travar(&self.pasta.join("estado.lock"), Duration::from_secs(5)).map_err(maquina)?;
        let arquivo = self.arquivo_de_estado();
        let ilegivel = arquivo.exists() && ler_json(&arquivo).is_none();
        let mut estado = self.ler().as_object().cloned().unwrap_or_default();
        if ilegivel {
            // Cópia antes de regravar; sem ela, nada é gravado.
            let nome = format!("estado.ilegivel-{}.json", crate::relogio::agora());
            fs::copy(&arquivo, self.pasta.join(&nome)).map_err(maquina)?;
            let bloqueada = estado.get("bloqueada").and_then(Value::as_str);
            let segue = bloqueada.map_or_else(String::new, |v| format!("; a {v} segue bloqueada"));
            let aviso =
                format!("`estado.json` do canal estava ilegível (cópia em `{nome}`){segue}");
            estado.insert("avisos".into(), json!([aviso]));
        }
        let r = f(&mut estado);
        gravar_json_recuo(&arquivo, &Value::Object(estado), 2).map_err(maquina)?;
        Ok(r)
    }

    /// Guarda um aviso para o próximo início de sessão, uma vez por `chave`.
    fn avisar(&self, chave: &str, texto: &str) {
        let _ = self.mudar(|e| {
            let mut dados = e.get("avisados").and_then(Value::as_array).cloned();
            let avisados = dados.get_or_insert_with(Vec::new);
            if avisados.iter().any(|a| a == chave) {
                return;
            }
            avisados.push(json!(chave));
            let sobra = avisados.len().saturating_sub(20);
            avisados.drain(..sobra);
            e.insert("avisados".into(), json!(avisados));
            let mut avisos = campo(&Value::Object(e.clone()), "avisos")
                .as_array()
                .cloned()
                .unwrap_or_default();
            avisos.push(json!(texto));
            e.insert("avisos".into(), json!(avisos));
        });
    }

    /// Aponta o marketplace para `v`. É a troca: um `rename` só.
    fn apontar(&self, v: &str) -> Result<(), Falha> {
        let manifesto = ler_json(&manifesto_de(&self.da_versao(v))).unwrap_or(Value::Null);
        let dado = json!({
            "name": "roteador-claude",
            "description": "Canal de atualização do roteador, mantido por `roteador atualizar`.",
            "owner": {"name": "Mantenedores do roteador-claude"},
            "plugins": [{
                "name": "roteador",
                "source": format!("./versoes/{v}"),
                "description": campo(&manifesto, "description").as_str().unwrap_or("Roteador"),
            }],
        });
        gravar_json_recuo(&self.marketplace(), &dado, 2).map_err(maquina)
    }

    /// Cópia do binário em caminho fixo. Falha aqui não desfaz a ativação: o lançador anterior
    /// (no Windows, pode estar em uso) continua achando a versão ativa.
    fn renovar_lancador(&self, v: &str) -> std::io::Result<()> {
        let destino = self.lancador();
        fs::create_dir_all(self.pasta.join("bin"))?;
        let temporario = destino.with_extension("novo");
        fs::copy(self.binario(v), &temporario)?;
        fs::rename(&temporario, &destino).inspect_err(|_| {
            let _ = fs::remove_file(&temporario);
        })
    }

    /// Ativa `v`, já em `versoes/`, e apaga as que saíram há mais de 14 dias.
    fn ativar(&self, v: &str, agora: i64) -> Result<Option<String>, Falha> {
        let antes = self.ativa().filter(|a| a != v);
        self.apontar(v)?;
        let _ = self.renovar_lancador(v);
        self.mudar(|e| {
            if let Some(a) = &antes {
                e.insert("anterior".into(), json!(a));
            }
            self.limpar(e, v, agora);
        })?;
        Ok(antes)
    }

    fn limpar(&self, e: &mut Map<String, Value>, ativa: &str, agora: i64) {
        let anterior = e.get("anterior").cloned().unwrap_or(Value::Null);
        let antigas = e.get("desativadas").cloned().unwrap_or(Value::Null);
        let mut desativadas = Map::new();
        for item in fs::read_dir(self.versoes()).into_iter().flatten().flatten() {
            let nome = item.file_name().to_string_lossy().into_owned();
            if versao(&nome).is_none() || nome == ativa {
                continue;
            }
            let desde = campo(&antigas, &nome).as_i64().unwrap_or(agora);
            let vencida = agora - desde > GUARDAR_S && anterior != nome.as_str();
            if vencida && fs::remove_dir_all(item.path()).is_ok() {
                continue;
            }
            desativadas.insert(nome, json!(desde));
        }
        e.insert("desativadas".into(), Value::Object(desativadas));
    }
}

fn manifesto_de(pasta: &Path) -> PathBuf {
    pasta.join(".claude-plugin").join("plugin.json")
}

/// Falta a checagem de hoje? Conta o dia local; data no futuro é de relógio errado e não segura.
fn vencida(estado: &Value, hoje: &str, agora: i64) -> bool {
    if campo(estado, "dia").as_str() != Some(hoje) {
        return true;
    }
    if campo(estado, "feita").as_bool() == Some(true) {
        return false;
    }
    let passou = agora - campo(estado, "tentativa_em").as_i64().unwrap_or(0);
    campo(estado, "tentativas").as_i64().unwrap_or(0) < TENTATIVAS_POR_DIA
        && !(0..ENTRE_TENTATIVAS_S).contains(&passou)
}

fn relogio() -> (String, i64) {
    let agora = crate::relogio::agora();
    (crate::relogio::dia_local(agora), agora)
}

// ------------------------------------------------------------- conferência
fn conferir_assinatura(chaves: &[Vec<u8>], somas: &[u8], assinatura: &[u8]) -> Result<(), Falha> {
    use ring::signature::{UnparsedPublicKey, ED25519};
    chaves
        .iter()
        .any(|k| {
            UnparsedPublicKey::new(&ED25519, k)
                .verify(somas, assinatura)
                .is_ok()
        })
        .then_some(())
        .ok_or_else(|| Falha::Assinatura("a assinatura de SHA256SUMS não confere".into()))
}

fn conferir_soma(somas: &[u8], nome: &str, pacote: &[u8]) -> Result<(), Falha> {
    let obtida: String = ring::digest::digest(&ring::digest::SHA256, pacote)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let texto = String::from_utf8_lossy(somas);
    let esperada = texto.lines().find_map(|l| {
        let (soma, arquivo) = l.split_once(char::is_whitespace)?;
        (arquivo.trim_start().trim_start_matches('*') == nome).then_some(soma)
    });
    match esperada {
        Some(s) if s.eq_ignore_ascii_case(&obtida) => Ok(()),
        Some(_) => Err(Falha::Assinatura(format!(
            "o SHA-256 de {nome} não confere"
        ))),
        None => Err(Falha::Assinatura(format!("{nome} não está em SHA256SUMS"))),
    }
}

/// Extrai em `destino` só arquivos e pastas comuns de dentro de `topo`.
fn extrair(pacote: &[u8], destino: &Path, topo: &str) -> Result<(), Falha> {
    let ruim = |m: String| Falha::Pacote(m);
    let leitor = flate2::read::GzDecoder::new(pacote).take(MAX_EXTRAIDO);
    let mut arquivo = tar::Archive::new(leitor);
    for item in arquivo.entries().map_err(|e| ruim(e.to_string()))? {
        let mut item = item.map_err(|e| ruim(e.to_string()))?;
        let caminho = item.path().map_err(|e| ruim(e.to_string()))?.into_owned();
        let tipo = item.header().entry_type();
        let comum = tipo.is_file() || tipo.is_dir();
        let dentro = caminho
            .components()
            .all(|p| matches!(p, Component::Normal(_)))
            && caminho.starts_with(topo);
        if !comum || !dentro {
            return Err(ruim(format!("entrada recusada: {}", caminho.display())));
        }
        if !item.unpack_in(destino).map_err(maquina)? {
            return Err(ruim(format!("entrada recusada: {}", caminho.display())));
        }
    }
    Ok(())
}

/// Primeiro `X.Y.Z` do texto (`2.1.358 (Claude Code)`, `>=2.1.323`).
fn versao_no_texto(texto: &str) -> Option<[u64; 3]> {
    texto
        .split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .find_map(versao)
}

/// Testa o pacote extraído em `pasta`, sem tocar no estado da máquina.
fn testar(
    pasta: &Path,
    v: &str,
    claude: Option<&str>,
    rascunho: &Path,
    prazo: Duration,
) -> Result<(), Falha> {
    let manifesto = ler_json(&manifesto_de(pasta))
        .ok_or_else(|| Falha::Pacote("plugin.json ausente ou inválido".into()))?;
    if campo(&manifesto, "version").as_str() != Some(v) {
        return Err(Falha::Pacote(format!("plugin.json não é da versão {v}")));
    }
    let pede = campo(campo(&manifesto, "engines"), "claude-code");
    if let Some(minima) = pede.as_str().and_then(versao_no_texto) {
        let tem = claude
            .and_then(|c| {
                let comando = [c.to_string(), "--version".into()];
                // Na pasta do pacote: nada do projeto entra na consulta.
                ExecutorReal
                    .executar(&comando, Some(pasta), &[], prazo)
                    .ok()
            })
            .and_then(|s| versao_no_texto(&String::from_utf8_lossy(&s.stdout)))
            .ok_or_else(|| {
                Falha::Maquina("não achei o Claude Code para conferir a versão dele".into())
            })?;
        if tem < minima {
            let [a, b, c] = minima;
            return Err(Falha::Maquina(format!(
                "a versão {v} pede o Claude Code {a}.{b}.{c} ou mais novo"
            )));
        }
    }
    let binario = pasta.join("bin").join(nome_do_binario());
    let raiz = ("CLAUDE_PLUGIN_ROOT".to_string(), exibir(pasta));
    let saida = ExecutorReal
        .executar(
            &[exibir(&binario), "versao".into()],
            None,
            std::slice::from_ref(&raiz),
            prazo,
        )
        .map_err(|e| match e {
            FalhaExecucao::Prazo => Falha::Demora(format!("`roteador versao` da {v}")),
            FalhaExecucao::Inicio(_) => Falha::Pacote("o binário não roda nesta máquina".into()),
        })?;
    let texto = String::from_utf8_lossy(&saida.stdout).into_owned();
    if !texto.contains(&format!("motor {v} ")) || !texto.contains(&format!("plugin {v}")) {
        return Err(Falha::Pacote(format!(
            "`roteador versao` não mostra {v} no motor e no plugin"
        )));
    }
    simular_inicio(&binario, raiz, rascunho, prazo)
}

/// `SessionStart` com projeto, usuário e estado temporários.
fn simular_inicio(
    binario: &Path,
    raiz: (String, String),
    rascunho: &Path,
    prazo: Duration,
) -> Result<(), Falha> {
    let (projeto, usuario) = (rascunho.join("projeto"), rascunho.join("usuario"));
    fs::create_dir_all(&projeto).map_err(maquina)?;
    fs::create_dir_all(&usuario).map_err(maquina)?;
    let entrada = rascunho.join("evento.json");
    let evento = json!({"hook_event_name": "SessionStart", "source": "startup",
                        "session_id": "teste-da-atualizacao", "cwd": exibir(&projeto)});
    fs::write(&entrada, evento.to_string()).map_err(maquina)?;
    let mut cmd = Command::new(binario);
    // As variáveis do roteador desta sessão levariam o teste ao estado de verdade.
    for (nome, _) in std::env::vars_os() {
        if nome.to_string_lossy().starts_with("ROTEADOR_") {
            cmd.env_remove(&nome);
        }
    }
    cmd.arg("hook")
        .env(raiz.0, raiz.1)
        .env("CLAUDE_CONFIG_DIR", &usuario)
        .env("CLAUDE_PROJECT_DIR", &projeto)
        .env("ROTEADOR_CONTINUIDADE_DIR", rascunho.join("continuidade"))
        .env(VAR_MODO, "desligada")
        .current_dir(&projeto)
        .stdin(fs::File::open(&entrada).map_err(maquina)?)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut filho = cmd
        .spawn()
        .map_err(|_| Falha::Pacote("o binário não roda nesta máquina".into()))?;
    let limite = Instant::now() + prazo;
    loop {
        match filho.try_wait().map_err(maquina)? {
            Some(s) if s.success() => return Ok(()),
            Some(_) => {
                return Err(Falha::Pacote("o início de sessão simulado falhou".into()));
            }
            None if Instant::now() > limite => {
                let _ = filho.kill();
                let _ = filho.wait();
                return Err(Falha::Demora("o início de sessão simulado".into()));
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

// ----------------------------------------------------------------- rede
/// De onde vêm as releases e quem as assina; os testes trocam os dois.
struct Origem {
    api: String,
    chaves: Vec<Vec<u8>>,
    token: Option<String>,
}

impl Origem {
    fn oficial(token: Option<String>) -> Origem {
        #[cfg(debug_assertions)]
        if let (Ok(api), Ok(chave)) = (
            std::env::var("ROTEADOR_TESTE_API"),
            std::env::var("ROTEADOR_TESTE_CHAVE"),
        ) {
            let chaves = vec![fs::read(chave).unwrap_or_default()];
            return Origem { api, chaves, token };
        }
        Origem {
            api: API.into(),
            chaves: CHAVES.iter().map(|k| k.to_vec()).collect(),
            token,
        }
    }

    /// O redirecionamento do download vai a outro host sem o token: o `ureq` não o repassa
    /// (`RedirectAuthHeaders::Never`, o padrão).
    fn baixar(&self, url: &str, aceita: &str, max: u64) -> Result<Vec<u8>, Falha> {
        // O endereço do pacote vem da resposta: o token só sai para a API.
        if !url.starts_with(&format!("{}/", self.api)) {
            return Err(Falha::Assinatura(
                "endereço de download fora da API do GitHub".into(),
            ));
        }
        let mut pedido = classificador::agente_http(PRAZO_REDE)
            .get(url)
            .header("accept", aceita)
            .header("user-agent", "roteador")
            .header("x-github-api-version", "2022-11-28");
        if let Some(t) = &self.token {
            pedido = pedido.header("authorization", format!("Bearer {t}"));
        }
        let resposta = pedido.call().map_err(|e| match e {
            // 401: token inválido. 404: repositório sem acesso.
            ureq::Error::StatusCode(401 | 404) => Falha::Token,
            outro => Falha::Rede(classificador::codigo_do_erro(&outro)),
        })?;
        resposta
            .into_body()
            .into_with_config()
            .limit(max)
            .read_to_vec()
            .map_err(|e| Falha::Rede(classificador::codigo_do_erro(&e)))
    }

    /// Release mais recente (a API já deixa de fora rascunho e pré-lançamento).
    fn release(&self) -> Result<(String, Value), Falha> {
        let url = format!("{}/repos/{REPOSITORIO}/releases/latest", self.api);
        let corpo = self.baixar(&url, "application/vnd.github+json", 4 << 20)?;
        let dado: Value =
            serde_json::from_slice(&corpo).map_err(|_| Falha::Rede("resposta inválida".into()))?;
        let v = campo(&dado, "tag_name")
            .as_str()
            .and_then(|t| t.strip_prefix('v'))
            .filter(|v| versao(v).is_some())
            .ok_or_else(|| Falha::Rede("release sem versão".into()))?
            .to_string();
        Ok((v, dado))
    }

    fn arquivo(&self, release: &Value, nome: &str, max: u64) -> Result<Vec<u8>, Falha> {
        let url = campo(release, "assets")
            .as_array()
            .into_iter()
            .flatten()
            .find(|a| campo(a, "name").as_str() == Some(nome))
            .and_then(|a| campo(a, "url").as_str())
            .ok_or_else(|| Falha::Assinatura(format!("a release não tem {nome}")))?;
        self.baixar(url, "application/octet-stream", max)
    }
}

// ------------------------------------------------------------ atualização
#[derive(Debug, PartialEq)]
enum Feito {
    EmDia(String),
    Bloqueada(String),
    /// Há versão nova, mas esta máquina só avisa.
    So(String),
    Ativada(Option<String>, String),
}

struct Pedido<'a> {
    canal: &'a Canal,
    origem: &'a Origem,
    /// Versão em uso, a que a nova precisa superar.
    atual: &'a str,
    /// Baixa e ativa; senão só avisa.
    ativar: bool,
    /// `--adotar`: aceita também a versão igual à atual, para criar o canal.
    adotar: bool,
    alvo: Option<&'a str>,
}

/// Uma checagem completa. `testar` recebe a pasta extraída, a versão e a pasta de rascunho.
fn procurar(
    p: &Pedido<'_>,
    agora: i64,
    testar: impl Fn(&Path, &str, &Path) -> Result<(), Falha>,
) -> Result<Feito, Falha> {
    let (nova, release) = p.origem.release()?;
    if !(maior(&nova, p.atual) || p.adotar && nova == p.atual) {
        return Ok(Feito::EmDia(p.atual.into()));
    }
    let estado = p.canal.ler();
    let bloqueada = campo(&estado, "bloqueada").as_str();
    if bloqueada.is_some_and(|b| !maior(&nova, b)) {
        return Ok(Feito::Bloqueada(nova));
    }
    let Some(alvo) = p.alvo.filter(|_| p.ativar) else {
        return Ok(Feito::So(nova));
    };
    let topo = format!("roteador-v{nova}-{alvo}");
    let nome = format!("{topo}.tar.gz");
    // Pasta fixa, sob `atualizar.lock`: sobra de uma queda sai aqui.
    let rascunho = p.canal.pasta.join("baixando");
    let _ = fs::remove_dir_all(&rascunho);
    let resultado = (|| {
        let somas = p.origem.arquivo(&release, "SHA256SUMS", 64 << 10)?;
        let assinatura = p.origem.arquivo(&release, "SHA256SUMS.sig", 1 << 10)?;
        conferir_assinatura(&p.origem.chaves, &somas, &assinatura)?;
        let pacote = p.origem.arquivo(&release, &nome, MAX_PACOTE)?;
        conferir_soma(&somas, &nome, &pacote)?;
        fs::create_dir_all(&rascunho).map_err(maquina)?;
        extrair(&pacote, &rascunho, &topo)?;
        let extraida = rascunho.join(&topo);
        testar(&extraida, &nova, &rascunho.join("teste"))?;
        let destino = p.canal.da_versao(&nova);
        fs::create_dir_all(p.canal.versoes()).map_err(maquina)?;
        // Sobra de uma ativação interrompida ou de um `--voltar`; a ativa nunca é tocada.
        if p.canal.ativa().as_deref() != Some(&nova) {
            if destino.exists() {
                fs::remove_dir_all(&destino).map_err(maquina)?;
            }
            fs::rename(&extraida, &destino).map_err(maquina)?;
        }
        let antes = p.canal.ativar(&nova, agora)?;
        Ok(Feito::Ativada(antes, nova.clone()))
    })();
    let _ = fs::remove_dir_all(&rascunho);
    if let Err(Falha::Pacote(_)) = &resultado {
        p.canal
            .mudar(|e| e.insert("bloqueada".into(), json!(nova)))?;
    }
    resultado
}

/// Registra a tentativa, procura e guarda o resultado e os avisos.
fn checar(
    p: &Pedido<'_>,
    agendado: bool,
    testar: impl Fn(&Path, &str, &Path) -> Result<(), Falha>,
) -> Option<Result<Feito, Falha>> {
    let _trava = travar(&p.canal.pasta.join("atualizar.lock"), Duration::ZERO).ok()?;
    let (hoje, agora) = relogio();
    let registro = p.canal.mudar(|e| {
        if agendado && !vencida(&Value::Object(e.clone()), &hoje, agora) {
            return false;
        }
        let mesmo_dia = e.get("dia").and_then(Value::as_str) == Some(&hoje);
        let antes = e.get("tentativas").and_then(Value::as_i64).unwrap_or(0);
        e.insert(
            "tentativas".into(),
            json!(if mesmo_dia { antes + 1 } else { 1 }),
        );
        e.insert("dia".into(), json!(hoje));
        e.insert("tentativa_em".into(), json!(agora));
        e.insert("feita".into(), json!(false));
        true
    });
    match registro {
        Ok(true) => {}
        Ok(false) => return None,
        Err(f) => return Some(Err(f)),
    }
    let r = procurar(p, agora, testar);
    let _ = p.canal.mudar(|e| {
        // Só o que passa sozinho merece outra tentativa no mesmo dia.
        let passageira = matches!(r, Err(Falha::Rede(_) | Falha::Demora(_)));
        e.insert("feita".into(), json!(!passageira));
        let erro = r.as_ref().err().map(Falha::texto);
        e.insert("ultimo_erro".into(), json!(erro));
        if r.is_ok() {
            if let Some(l) = e.get_mut("avisados").and_then(Value::as_array_mut) {
                l.retain(|a| a != "token");
            }
        }
    });
    match &r {
        Ok(Feito::Ativada(Some(antes), v)) => p.canal.avisar(
            &format!("ativada:{v}:{agora}"),
            &format!("atualizado: {antes} → {v}. Para voltar: `roteador atualizar --voltar`"),
        ),
        Ok(Feito::So(v)) => p.canal.avisar(&format!("nova:{v}"), &aviso_de_nova(p, v)),
        Err(f @ Falha::Token) => p.canal.avisar("token", &nao_atualizou(f)),
        Err(
            f @ (Falha::Assinatura(_) | Falha::Pacote(_) | Falha::Demora(_) | Falha::Maquina(_)),
        ) => {
            let texto = nao_atualizou(f);
            p.canal.avisar(&texto, &texto);
        }
        _ => {}
    }
    Some(r)
}

fn nao_atualizou(f: &Falha) -> String {
    format!("não atualizei: {}", f.texto())
}

fn aviso_de_nova(p: &Pedido<'_>, v: &str) -> String {
    let como = if p.alvo.is_none() {
        "Não há pacote pronto para este sistema: compile a partir do código"
    } else if p.canal.ativa().is_some() {
        "Para instalar: `roteador atualizar`"
    } else {
        "Para instalar e receber as próximas: `roteador atualizar --adotar`"
    };
    format!("há a versão {v} (em uso: {}). {como}", p.atual)
}

// ------------------------------------------------------- início da sessão
/// Avisos pendentes, mostrados uma vez.
pub fn avisos(c: &Caminhos) -> Vec<String> {
    let canal = Canal::de(c);
    let tem = |e: &Value| campo(e, "avisos").as_array().is_some_and(|a| !a.is_empty());
    if !tem(&canal.ler()) {
        return Vec::new();
    }
    let lista = canal.mudar(|e| e.remove("avisos")).ok().flatten();
    lista
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|a| a.as_str().map(str::to_string))
        .collect()
}

/// No início da sessão: se a checagem do dia falta, lança-a em outro processo e segue.
pub fn lancar_se_vencida(c: &Caminhos) {
    let (hoje, agora) = relogio();
    if modo(c) == Modo::Desligada || !vencida(&Canal::de(c).ler(), &hoje, agora) {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut cmd = Command::new(exe);
    cmd.args(["atualizar", "--agendado"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    crate::verificador::destacar(&mut cmd);
    let _ = cmd.spawn();
}

/// Checagem do dia, chamada pelo timer e pelo processo lançado no início da sessão.
pub fn agendada(c: &Caminhos) {
    if modo(c) != Modo::Desligada {
        let _ = rodar(c, true, false);
    }
}

fn rodar(c: &Caminhos, agendado: bool, adotar: bool) -> Option<Result<Feito, Falha>> {
    let canal = Canal::de(c);
    let (hoje, agora) = relogio();
    // Antes de pedir o token ao `gh`: o timer passa aqui a cada poucos minutos.
    if agendado && !vencida(&canal.ler(), &hoje, agora) {
        return None;
    }
    let em_uso = canal.em_uso();
    let atual = if em_uso { canal.ativa() } else { None }
        .or_else(roteador::versao_plugin)
        .unwrap_or_else(|| VERSAO_MOTOR.into());
    let origem = Origem::oficial(token(c));
    let p = Pedido {
        canal: &canal,
        origem: &origem,
        atual: &atual,
        // `avisar` segura só a checagem automática: o comando é um pedido direto.
        ativar: adotar || em_uso && (!agendado || modo(c) == Modo::Automatica),
        adotar,
        alvo: alvo(),
    };
    let claude = claude_da_maquina(c);
    checar(&p, agendado, |pasta, v, rascunho| {
        testar(pasta, v, claude.as_deref(), rascunho, PRAZO_TESTE)
    })
}

/// Claude Code que a atualização executa: o do `.env` do usuário, senão o do PATH ou de
/// `~/.local/bin`. A configuração do projeto e o ambiente ficam de fora: um repositório clonado
/// não escolhe o binário.
fn claude_da_maquina(c: &Caminhos) -> Option<String> {
    segredos::do_arquivo(VAR_CLAUDE, &env_do_usuario(c)).or_else(|| localizar_claude(&Map::new()))
}

// ---------------------------------------------------------------- comando
const USO: &str = "uso: roteador atualizar [--voltar | --estado | --adotar]";

pub fn comando(c: &Caminhos, args: &[String], desligado: bool) -> i32 {
    if desligado {
        eprintln!("roteador: desligado (kill switch); nada atualizado");
        return 0;
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let feito = match args[..] {
        [] => mostrar(rodar(c, false, false)),
        ["--agendado"] => {
            agendada(c);
            return 0;
        }
        ["--estado"] => {
            print!("{}", estado(c));
            return 0;
        }
        ["--voltar"] => voltar(&Canal::de(c), relogio().1),
        ["--adotar"] => adotar(c),
        _ => {
            eprintln!("{USO}");
            return 2;
        }
    };
    match feito {
        Ok(t) => {
            println!("{t}");
            0
        }
        Err(e) => {
            eprintln!("erro: {e}");
            1
        }
    }
}

fn mostrar(r: Option<Result<Feito, Falha>>) -> Result<String, String> {
    match r {
        None => Err("outra atualização está em andamento".into()),
        Some(Err(f)) => Err(f.texto()),
        Some(Ok(Feito::EmDia(v))) => Ok(format!("em dia: {v}")),
        Some(Ok(Feito::Bloqueada(v))) => Ok(format!(
            "a versão {v} está bloqueada (não passou no teste ou saiu com `--voltar`); a próxima \
             maior entra"
        )),
        Some(Ok(Feito::So(v))) => Ok(format!(
            "há a versão {v}; o plugin em uso não vem do canal. Para instalar: `roteador \
             atualizar --adotar`"
        )),
        Some(Ok(Feito::Ativada(_, v))) => Ok(format!("{v} ativada; vale para as próximas sessões")),
    }
}

fn voltar(canal: &Canal, agora: i64) -> Result<String, String> {
    let _trava = travar(&canal.pasta.join("atualizar.lock"), Duration::ZERO)
        .map_err(|_| "outra atualização está em andamento".to_string())?;
    let estado = canal.ler();
    let saiu = canal
        .ativa()
        .ok_or("o canal não existe; veja `roteador atualizar --adotar`")?;
    let volta = campo(&estado, "anterior")
        .as_str()
        .filter(|v| versao(v).is_some() && *v != saiu && canal.binario(v).is_file())
        .ok_or("não há versão anterior guardada")?;
    canal.ativar(volta, agora).map_err(|f| f.texto())?;
    canal
        .mudar(|e| {
            e.insert("bloqueada".into(), json!(saiu));
            // A que saiu não é destino de outro `--voltar`.
            e.insert("anterior".into(), Value::Null);
            e.remove("avisos");
        })
        .map_err(|f| f.texto())?;
    Ok(format!(
        "{volta} ativada e {saiu} bloqueada; vale para as próximas sessões"
    ))
}

fn estado(c: &Caminhos) -> String {
    let canal = Canal::de(c);
    let e = canal.ler();
    let texto = |v: &Value| v.as_str().unwrap_or("-").to_string();
    let modo = match modo(c) {
        Modo::Automatica => "automatica",
        Modo::Avisar => "avisar",
        Modo::Desligada => "desligada",
    };
    let checagem = campo(&e, "tentativa_em")
        .as_i64()
        .map(roteador_nucleo::tempo::escrever_iso)
        .unwrap_or_else(|| "-".into());
    format!(
        "modo: {modo}\ncanal: {}{}\nativa: {}\nanterior: {}\nbloqueada: {}\n\
         última checagem: {checagem}\núltimo erro: {}\n",
        exibir(&canal.pasta),
        if canal.em_uso() {
            ""
        } else {
            " (o plugin em uso vem de outra pasta)"
        },
        canal.ativa().as_deref().unwrap_or("-"),
        texto(campo(&e, "anterior")),
        texto(campo(&e, "bloqueada")),
        texto(campo(&e, "ultimo_erro")),
    )
}

/// Instala a última release no canal, troca a origem do marketplace e regrava o agendador que o
/// instalador gerou. Registrar o marketplace de novo, com o mesmo nome, troca só a origem: o
/// plugin continua instalado nos mesmos escopos (conferido no Claude Code 2.1.358).
fn adotar(c: &Caminhos) -> Result<String, String> {
    let canal = Canal::de(c);
    if canal.ativa().is_none() {
        match rodar(c, false, true) {
            Some(Ok(Feito::Ativada(..))) => {}
            Some(Ok(Feito::EmDia(v))) => {
                return Err(format!(
                    "a versão em uso ({v}) é mais nova que a última release"
                ))
            }
            outro => return mostrar(outro).and_then(Err),
        }
    }
    let v = canal.ativa().ok_or("o canal não foi criado")?;
    let claude = claude_da_maquina(c).ok_or("não achei o Claude Code")?;
    let plugin = "roteador@roteador-claude";
    for args in [
        vec!["plugin", "marketplace", "add"],
        vec!["plugin", "install", plugin],
    ] {
        let mut comando: Vec<String> = vec![claude.clone()];
        comando.extend(args.iter().map(|a| a.to_string()));
        if args.last() == Some(&"add") {
            comando.push(exibir(&canal.pasta));
        } else if instalado(&claude, plugin) {
            continue;
        }
        let ok = ExecutorReal
            .executar(&comando, None, &[], Duration::from_secs(120))
            .is_ok_and(|s| s.codigo == 0);
        if !ok {
            return Err(format!(
                "`claude {}` falhou; o canal está pronto, rode-o à mão com {}",
                args.join(" "),
                exibir(&canal.pasta)
            ));
        }
    }
    let mut linhas = vec![format!("canal {} na versão {v}", exibir(&canal.pasta))];
    // Os testes rodam o binário de depuração e não podem tocar no agendador da máquina.
    if !cfg!(debug_assertions) {
        linhas.extend(instalar::trocar_binario_do_agendador(&canal.lancador()));
    }
    Ok(linhas.join("\n"))
}

fn instalado(claude: &str, plugin: &str) -> bool {
    let comando = [claude, "plugin", "list", "--json"].map(String::from);
    ExecutorReal
        .executar(&comando, None, &[], Duration::from_secs(60))
        .ok()
        .and_then(|s| serde_json::from_slice::<Value>(&s.stdout).ok())
        .and_then(|v| v.as_array().cloned())
        .is_some_and(|l| l.iter().any(|p| campo(p, "id").as_str() == Some(plugin)))
}

// --------------------------------------------------------------- lançador
/// Se este processo é o lançador do canal (`<canal>/bin/roteador`), executa o binário da versão
/// ativa com os mesmos argumentos; se ele não rodar, o da anterior.
pub fn como_lancador() -> Option<i32> {
    let exe = std::env::current_exe().ok()?;
    let pasta = exe.parent()?.parent()?.to_path_buf();
    // O pacote também traz `.claude-plugin/marketplace.json`; só o canal tem `versoes/`.
    if !pasta.join("versoes").is_dir() {
        return None;
    }
    let canal = Canal { pasta };
    let estado = canal.ler();
    let anterior = campo(&estado, "anterior").as_str().map(str::to_string);
    for v in [canal.ativa(), anterior].into_iter().flatten() {
        if versao(&v).is_none() {
            continue;
        }
        let mut cmd = Command::new(canal.binario(&v));
        cmd.args(std::env::args_os().skip(1))
            .env(VAR_CANAL, &canal.pasta)
            .env("CLAUDE_PLUGIN_ROOT", canal.da_versao(&v));
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // Só volta se não conseguiu trocar de programa.
            let _ = cmd.exec();
        }
        #[cfg(not(unix))]
        if let Ok(s) = cmd.status() {
            return Some(s.code().unwrap_or(1));
        }
    }
    eprintln!("roteador: nenhuma versão do canal pôde ser executada");
    Some(1)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[path = "../tests/apoio/releases.rs"]
mod releases;

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::releases::{assinar, chave, pacote, soma, Releases};
    use super::*;
    use roteador_ferramentas::corpus::Temporario;
    use std::cell::Cell;

    const ALVO: &str = "sistema-de-teste";

    struct Bancada {
        temp: Temporario,
        servidor: Releases,
        canal: Canal,
    }

    fn bancada() -> Bancada {
        let temp = Temporario::novo("roteador-atualizar-").unwrap();
        let pasta = temp.0.join("canal");
        fs::create_dir_all(&pasta).unwrap();
        Bancada {
            temp,
            servidor: Releases::novo(),
            canal: Canal { pasta },
        }
    }

    impl Bancada {
        fn publicar(&self, v: &str) {
            let topo = format!("roteador-v{v}-{ALVO}");
            let arquivos = [
                (
                    format!("{topo}/.claude-plugin/plugin.json"),
                    json!({"version": v, "description": "d"}).to_string(),
                ),
                (format!("{topo}/bin/{}", nome_do_binario()), v.to_string()),
            ];
            self.servidor.publicar(v, ALVO, pacote(&arquivos));
        }

        fn origem(&self) -> Origem {
            Origem {
                api: self.servidor.api.clone(),
                chaves: vec![chave()],
                token: Some("token-de-teste".into()),
            }
        }

        fn checar(&self, atual: &str, passa: bool) -> Result<Feito, Falha> {
            self.checar_com(atual, true, Some(ALVO), passa)
        }

        fn checar_com(
            &self,
            atual: &str,
            ativar: bool,
            alvo: Option<&str>,
            passa: bool,
        ) -> Result<Feito, Falha> {
            let origem = self.origem();
            let p = Pedido {
                canal: &self.canal,
                origem: &origem,
                atual,
                ativar,
                adotar: false,
                alvo,
            };
            let r = checar(&p, false, |_, _, _| {
                passa
                    .then_some(())
                    .ok_or_else(|| Falha::Pacote("teste".into()))
            });
            r.expect("trava livre")
        }

        fn avisos(&self) -> Vec<Value> {
            let lista = campo(&self.canal.ler(), "avisos").as_array().cloned();
            lista.unwrap_or_default()
        }

        fn versoes(&self) -> Vec<String> {
            let mut l: Vec<String> = fs::read_dir(self.canal.versoes())
                .into_iter()
                .flatten()
                .flatten()
                .map(|i| i.file_name().to_string_lossy().into_owned())
                .collect();
            l.sort();
            l
        }
    }

    #[test]
    fn versao_so_com_tres_numeros() {
        assert!(maior("0.10.0", "0.9.9"));
        assert!(!maior("0.9.0", "0.9.0"));
        for ruim in [
            "1.0",
            "1.0.0-rc.1",
            "../1.0.0",
            "1.0.0.0",
            "",
            "1..0",
            "+1.0.0",
        ] {
            assert_eq!(versao(ruim), None, "{ruim}");
        }
        assert_eq!(versao_no_texto(">=2.1.323"), Some([2, 1, 323]));
        assert_eq!(versao_no_texto("2.1.358 (Claude Code)"), Some([2, 1, 358]));
    }

    #[test]
    fn checagem_vence_no_dia_seguinte_ou_apos_uma_hora_de_falha() {
        let e = |dia: &str, feita: bool, em: i64, n: i64| json!({"dia": dia, "feita": feita, "tentativa_em": em, "tentativas": n});
        let agora = 100_000;
        assert!(vencida(&json!({}), "d1", agora));
        assert!(vencida(&json!("lixo"), "d1", agora));
        assert!(vencida(&e("d0", true, agora, 1), "d1", agora));
        assert!(!vencida(&e("d1", true, 0, 1), "d1", agora));
        assert!(!vencida(&e("d1", false, agora - 3599, 1), "d1", agora));
        assert!(vencida(&e("d1", false, agora - 3600, 2), "d1", agora));
        assert!(!vencida(&e("d1", false, agora - 9000, 3), "d1", agora));
        // Relógio que andou para trás não segura a checagem.
        assert!(vencida(&e("d1", false, agora + 9000, 1), "d1", agora));
        assert!(vencida(&e("d9", true, agora + 9_000_000, 1), "d1", agora));
    }

    #[test]
    fn versao_maior_e_ativada_e_avisada_uma_vez() {
        let b = bancada();
        b.publicar("1.0.0");
        assert_eq!(
            b.checar("0.9.0", true),
            Ok(Feito::Ativada(None, "1.0.0".into()))
        );
        b.publicar("1.1.0");
        assert_eq!(
            b.checar("1.0.0", true),
            Ok(Feito::Ativada(Some("1.0.0".into()), "1.1.0".into()))
        );
        assert_eq!(b.canal.ativa().as_deref(), Some("1.1.0"));
        assert_eq!(b.versoes(), ["1.0.0", "1.1.0"]);
        assert_eq!(
            fs::read_to_string(b.canal.lancador()).unwrap(),
            "1.1.0",
            "o lançador acompanha a versão"
        );
        assert_eq!(b.avisos().len(), 1);
        assert!(b.avisos()[0].as_str().unwrap().contains("1.0.0 → 1.1.0"));
        assert!(!b.canal.pasta.join("baixando").exists());
        assert_eq!(b.checar("1.1.0", true), Ok(Feito::EmDia("1.1.0".into())));
    }

    #[test]
    fn versao_menor_ou_igual_nao_baixa() {
        let b = bancada();
        b.publicar("1.0.0");
        for atual in ["1.0.0", "1.2.0"] {
            assert_eq!(b.checar(atual, true), Ok(Feito::EmDia(atual.into())));
        }
        assert!(b.servidor.pedidos("/asset/").is_empty());
        assert!(b.versoes().is_empty());
    }

    #[test]
    fn token_nao_segue_no_redirecionamento() {
        let b = bancada();
        b.publicar("1.0.0");
        b.checar("0.9.0", true).unwrap();
        let (api, blob) = (b.servidor.pedidos("/asset/"), b.servidor.pedidos("/blob/"));
        assert_eq!((api.len(), blob.len()), (3, 3));
        assert!(api.iter().all(|p| p.contains("bearer token-de-teste")));
        assert!(!blob.iter().any(|p| p.contains("token-de-teste")));
        let r = b.origem().baixar("http://127.0.0.1:1/x", "*/*", 9);
        assert!(matches!(r, Err(Falha::Assinatura(_))), "fora da API");
    }

    #[test]
    fn assinatura_ou_soma_errada_descarta_sem_extrair() {
        for alvo in ["SHA256SUMS", "SHA256SUMS.sig", ".tar.gz"] {
            let b = bancada();
            b.publicar("1.0.0");
            b.servidor.adulterar(alvo);
            for _ in 0..2 {
                let r = b.checar("0.9.0", true);
                assert!(matches!(r, Err(Falha::Assinatura(_))), "{alvo}: {r:?}");
            }
            assert!(b.versoes().is_empty() && b.canal.ativa().is_none());
            assert_eq!(b.avisos().len(), 1, "{alvo}: aviso único");
            // Não bloqueia: a release pode ser corrigida.
            assert!(campo(&b.canal.ler(), "bloqueada").is_null());
        }
    }

    #[test]
    fn a_chave_embutida_nao_aceita_outra_assinatura() {
        assert_eq!(CHAVES[0].len(), 32);
        let oficial: Vec<Vec<u8>> = CHAVES.iter().map(|k| k.to_vec()).collect();
        assert!(conferir_assinatura(&oficial, b"x", &assinar(b"x")).is_err());
        assert!(conferir_assinatura(&[chave()], b"x", &assinar(b"x")).is_ok());
    }

    #[test]
    fn a_chave_embutida_aceita_a_assinatura_do_openssl() {
        // Feita com a chave da release e o mesmo comando do `release.yml`.
        let somas =
            "73cb3858a687a8494ca3323053016282f3dad39d42cf62ca4e79dda2aac7d9ac  roteador-a.tar.gz\n";
        let assinatura = "337d5dbc753142d6260bd8a9ac53049b62f7b009cff1df824110a0ab3b635b451f779cc885ac0d47419bfea0fd72cf6e534382e188e73066ff164b17a3b8630e";
        let assinatura: Vec<u8> = (0..128)
            .step_by(2)
            .map(|i| u8::from_str_radix(&assinatura[i..i + 2], 16).unwrap())
            .collect();
        let oficial: Vec<Vec<u8>> = CHAVES.iter().map(|k| k.to_vec()).collect();
        assert!(conferir_assinatura(&oficial, somas.as_bytes(), &assinatura).is_ok());
    }

    #[test]
    fn pacote_de_outro_nome_nao_passa_pela_soma() {
        let somas = format!("{}  roteador-v1.0.0-a.tar.gz\n", soma(b"p")).into_bytes();
        assert!(conferir_soma(&somas, "roteador-v1.0.0-a.tar.gz", b"p").is_ok());
        assert!(conferir_soma(&somas, "roteador-v2.0.0-a.tar.gz", b"p").is_err());
    }

    /// Pacote de uma entrada só, com o nome gravado sem a checagem do `tar::Builder`.
    fn entrada(nome: &str, tipo: tar::EntryType, link: Option<&str>) -> Vec<u8> {
        let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut t = tar::Builder::new(gz);
        let mut h = tar::Header::new_gnu();
        h.as_old_mut().name[..nome.len()].copy_from_slice(nome.as_bytes());
        h.set_entry_type(tipo);
        h.set_size(0);
        h.set_mode(0o644);
        if let Some(l) = link {
            h.set_link_name(l).unwrap();
        }
        h.set_cksum();
        t.append(&h, std::io::empty()).unwrap();
        t.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn extracao_recusa_links_e_caminhos_para_fora() {
        use tar::EntryType as T;
        let b = bancada();
        let destino = b.temp.0.join("d");
        fs::create_dir_all(&destino).unwrap();
        for (nome, tipo, link) in [
            ("topo/../../fora", T::Regular, None),
            ("/fora", T::Regular, None),
            ("outro/arquivo", T::Regular, None),
            ("topo/link", T::Symlink, Some("/etc/passwd")),
            ("topo/link", T::Link, Some("topo/x")),
            ("topo/fifo", T::Fifo, None),
        ] {
            let r = extrair(&entrada(nome, tipo, link), &destino, "topo");
            assert!(matches!(r, Err(Falha::Pacote(_))), "{nome}: {r:?}");
        }
        assert!(!b.temp.0.join("fora").exists());
        assert!(extrair(&entrada("topo/ok", T::Regular, None), &destino, "topo").is_ok());
        assert!(extrair(b"nao e gzip", &destino, "topo").is_err());
    }

    #[test]
    fn pacote_reprovado_bloqueia_so_ate_a_proxima_versao() {
        let b = bancada();
        b.publicar("1.0.0");
        assert!(matches!(b.checar("0.9.0", false), Err(Falha::Pacote(_))));
        assert_eq!(
            b.checar("0.9.0", true),
            Ok(Feito::Bloqueada("1.0.0".into()))
        );
        b.publicar("1.0.1");
        assert!(matches!(b.checar("0.9.0", true), Ok(Feito::Ativada(..))));
    }

    #[test]
    fn voltar_reativa_a_anterior_e_nao_reinstala() {
        let b = bancada();
        assert!(voltar(&b.canal, 0).is_err(), "sem canal");
        b.publicar("1.0.0");
        b.checar("0.9.0", true).unwrap();
        assert!(voltar(&b.canal, 0).is_err(), "sem anterior");
        b.publicar("1.1.0");
        b.checar("1.0.0", true).unwrap();
        voltar(&b.canal, 0).unwrap();
        assert_eq!(b.canal.ativa().as_deref(), Some("1.0.0"));
        assert_eq!(
            b.checar("1.0.0", true),
            Ok(Feito::Bloqueada("1.1.0".into()))
        );
        assert_eq!(b.canal.ativa().as_deref(), Some("1.0.0"));
        assert!(voltar(&b.canal, 0).is_err(), "não volta para a bloqueada");
    }

    #[test]
    fn fora_do_canal_ou_sem_pacote_so_avisa() {
        let b = bancada();
        b.publicar("1.0.0");
        for _ in 0..2 {
            let r = b.checar_com("0.9.0", false, Some(ALVO), true);
            assert_eq!(r, Ok(Feito::So("1.0.0".into())));
        }
        assert_eq!(b.avisos().len(), 1);
        assert!(b.avisos()[0].as_str().unwrap().contains("--adotar"));
        let r = b.checar_com("0.9.0", true, None, true);
        assert_eq!(r, Ok(Feito::So("1.0.0".into())));
        assert!(b.servidor.pedidos("/asset/").is_empty() && b.versoes().is_empty());
    }

    #[test]
    fn sem_rede_tenta_de_novo_e_nao_avisa() {
        let b = bancada();
        let origem = Origem {
            api: "http://127.0.0.1:1".into(),
            ..b.origem()
        };
        let p = Pedido {
            canal: &b.canal,
            origem: &origem,
            atual: "0.9.0",
            ativar: true,
            adotar: false,
            alvo: Some(ALVO),
        };
        let r = checar(&p, true, |_, _, _| Ok(())).unwrap();
        assert!(matches!(r, Err(Falha::Rede(_))));
        assert!(b.avisos().is_empty());
        assert_eq!(campo(&b.canal.ler(), "feita"), &json!(false));
        assert!(
            checar(&p, true, |_, _, _| Ok(())).is_none(),
            "espera 1 hora"
        );
    }

    #[test]
    fn trava_ocupada_sai_sem_consultar() {
        let b = bancada();
        b.publicar("1.0.0");
        let _dona = travar(&b.canal.pasta.join("atualizar.lock"), Duration::ZERO).unwrap();
        let (origem, testes) = (b.origem(), Cell::new(0));
        let p = Pedido {
            canal: &b.canal,
            origem: &origem,
            atual: "0.9.0",
            ativar: true,
            adotar: false,
            alvo: Some(ALVO),
        };
        let r = checar(&p, true, |_, _, _| {
            testes.set(1);
            Ok(())
        });
        assert!(r.is_none() && testes.get() == 0);
        assert!(b.servidor.pedidos("").is_empty());
    }

    #[test]
    fn estado_ilegivel_nao_reativa_a_bloqueada() {
        for lixo in ["{quebrado", "", "[1]"] {
            let b = bancada();
            b.publicar("1.0.0");
            b.checar("0.9.0", true).unwrap();
            b.publicar("1.1.0");
            b.checar("1.0.0", true).unwrap();
            voltar(&b.canal, 0).unwrap();
            fs::write(b.canal.pasta.join("estado.json"), lixo).unwrap();
            assert_eq!(
                b.checar("1.0.0", true),
                Ok(Feito::Bloqueada("1.1.0".into())),
                "{lixo}"
            );
            assert_eq!(b.canal.ativa().as_deref(), Some("1.0.0"));
            assert_eq!(campo(&b.canal.ler(), "bloqueada"), &json!("1.1.0"));
            let avisos = b.avisos();
            assert!(
                avisos[0].as_str().unwrap().contains("ilegível"),
                "{avisos:?}"
            );
            let copia = fs::read_dir(&b.canal.pasta)
                .unwrap()
                .flatten()
                .find(|i| {
                    i.file_name()
                        .to_string_lossy()
                        .starts_with("estado.ilegivel-")
                })
                .expect("cópia do arquivo ilegível");
            assert_eq!(fs::read_to_string(copia.path()).unwrap(), lixo);
        }
    }

    #[cfg(unix)]
    #[test]
    fn demora_no_teste_nao_bloqueia_a_versao() {
        use std::os::unix::fs::PermissionsExt;
        // Demora no `versao` e, em seguida, no início de sessão.
        for script in [
            "exec sleep 20",
            "case $1 in versao) echo 'motor 1.0.0 (x), plugin 1.0.0';; *) exec sleep 20;; esac",
        ] {
            let b = bancada();
            b.publicar("1.0.0");
            let origem = b.origem();
            let p = Pedido {
                canal: &b.canal,
                origem: &origem,
                atual: "0.9.0",
                ativar: true,
                adotar: false,
                alvo: Some(ALVO),
            };
            let r = checar(&p, false, |pasta, v, rascunho| {
                let binario = pasta.join("bin").join(nome_do_binario());
                let texto = format!("#!/bin/sh\n[ \"$1\" = sonda ] && exit 0\n{script}\n");
                fs::write(&binario, texto).unwrap();
                fs::set_permissions(&binario, fs::Permissions::from_mode(0o755)).unwrap();
                // Outro teste pode ter herdado o descritor da escrita (ETXTBSY).
                while Command::new(&binario).arg("sonda").status().is_err() {
                    std::thread::sleep(Duration::from_millis(20));
                }
                testar(pasta, v, None, rascunho, Duration::from_secs(2))
            });
            assert!(matches!(r, Some(Err(Falha::Demora(_)))), "{script}: {r:?}");
            assert!(campo(&b.canal.ler(), "bloqueada").is_null());
            assert_eq!(campo(&b.canal.ler(), "feita"), &json!(false));
            assert!(matches!(b.checar("0.9.0", true), Ok(Feito::Ativada(..))));
        }
    }

    #[test]
    fn estado_corrompido_sem_versao_fora_vale_como_vazio() {
        let b = bancada();
        fs::write(b.canal.pasta.join("estado.json"), "{quebrado").unwrap();
        b.publicar("1.0.0");
        assert!(matches!(b.checar("0.9.0", true), Ok(Feito::Ativada(..))));
        assert!(campo(&b.canal.ler(), "dia").is_string());
    }

    #[test]
    fn versao_desativada_sai_depois_de_14_dias() {
        let b = bancada();
        for v in ["1.0.0", "1.1.0", "1.2.0"] {
            fs::create_dir_all(b.canal.binario(v).parent().unwrap()).unwrap();
            fs::write(b.canal.binario(v), v).unwrap();
        }
        b.canal.ativar("1.0.0", 0).unwrap();
        b.canal.ativar("1.1.0", 0).unwrap();
        b.canal.ativar("1.2.0", GUARDAR_S).unwrap();
        assert_eq!(b.versoes().len(), 3, "ainda no prazo");
        b.canal.ativar("1.2.0", GUARDAR_S + 1).unwrap();
        assert_eq!(b.versoes(), ["1.1.0", "1.2.0"], "a anterior fica");
    }
}
