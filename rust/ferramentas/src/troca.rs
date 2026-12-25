//! Troca dos ganchos do VPS para o plugin (M5.5): `--status` e `--reverter`.
//!
//! A troca em si já foi feita em 2026-12-24; aqui ficam a conferência e a reversão, que restaura
//! o backup, confere o sha256 de cada cópia antes de tocar em qualquer arquivo e recusa arquivo alterado depois da
//! troca (a não ser com `--forcar`). Só biblioteca padrão + `sha2`, `regex` e `serde_json`.

use regex::Regex;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::env;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

const MARKETPLACE: &str = "roteador-claude";
const PLUGIN: &str = "roteador";
const ARQ_DESLIGADO: &str = "roteador-desligado";

/// Opções do comando.
pub struct Opcoes {
    pub reverter: Option<String>,
    pub status: bool,
    pub forcar: bool,
    pub sem_timer: bool,
    pub sem_recarregar: bool,
    pub backups: Option<PathBuf>,
    pub projeto: PathBuf,
    pub plugin: PathBuf,
    pub unit: PathBuf,
    pub settings_global: Option<PathBuf>,
    pub claude_json: Option<PathBuf>,
}

fn variavel(nome: &str) -> Option<PathBuf> {
    env::var(nome)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(|v| expandir(&v))
}

fn expandir(caminho: &str) -> PathBuf {
    match caminho.strip_prefix("~/") {
        Some(resto) => env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join(resto),
        None => PathBuf::from(caminho),
    }
}

/// `CLAUDE_CONFIG_DIR` ou `~/.claude`.
fn config_claude() -> PathBuf {
    variavel("CLAUDE_CONFIG_DIR").unwrap_or_else(|| {
        env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join(".claude")
    })
}

fn kill_switch() -> PathBuf {
    config_claude().join(ARQ_DESLIGADO)
}

fn claude_json_padrao() -> PathBuf {
    match variavel("CLAUDE_CONFIG_DIR") {
        Some(base) => base.join(".claude.json"),
        None => env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join(".claude.json"),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn sha256_arquivo(caminho: &Path) -> Option<String> {
    fs::read(caminho).ok().map(|b| sha256_hex(&b))
}

fn ler_json(caminho: &Path) -> Result<Map<String, Value>, String> {
    let texto = match fs::read_to_string(caminho) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(e) => return Err(format!("{}: {e}", caminho.display())),
    };
    match serde_json::from_str::<Value>(&texto)
        .map_err(|e| format!("{}: {e}", caminho.display()))?
    {
        Value::Object(m) => Ok(m),
        _ => Err(format!("{}: não é um objeto JSON", caminho.display())),
    }
}

/// JSON com indentação de 2 espaços e quebra final.
fn texto_json(dados: &Map<String, Value>) -> Result<String, String> {
    serde_json::to_string_pretty(dados)
        .map(|t| format!("{t}\n"))
        .map_err(|e| e.to_string())
}

/// Grava por temporário + renomeação, com o modo e o dono do arquivo original (ou o da pasta).
fn gravar_atomico(caminho: &Path, texto: &str, modo: Option<u32>) -> Result<(), String> {
    if let Some(pai) = caminho.parent() {
        fs::create_dir_all(pai).map_err(|e| e.to_string())?;
    }
    let (modo_final, dono) = match fs::metadata(caminho) {
        Ok(m) => (
            modo.unwrap_or(m.permissions().mode() & 0o777),
            Some((m.uid(), m.gid())),
        ),
        Err(_) => {
            let pasta = caminho.parent().and_then(|p| fs::metadata(p).ok());
            (modo.unwrap_or(0o600), pasta.map(|m| (m.uid(), m.gid())))
        }
    };
    let nome = caminho
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("arquivo");
    let tmp = caminho.with_file_name(format!(".{nome}.{}.tmp", std::process::id()));
    {
        let mut f = fs::File::create(&tmp).map_err(|e| e.to_string())?;
        f.write_all(texto.as_bytes()).map_err(|e| e.to_string())?;
    }
    fs::set_permissions(&tmp, fs::Permissions::from_mode(modo_final)).map_err(|e| e.to_string())?;
    if let Some((uid, gid)) = dono {
        // Sem privilégio o `chown` falha; o arquivo continua com o dono de quem gravou.
        let _ = std::os::unix::fs::chown(&tmp, Some(uid), Some(gid));
    }
    fs::rename(&tmp, caminho).map_err(|e| e.to_string())
}

/// Sentinela do JSON de backup para "a chave não existia antes".
#[cfg(test)]
fn ausente() -> Value {
    json!({"__ausente__": true})
}

fn e_ausente(v: &Value) -> bool {
    v.get("__ausente__").and_then(Value::as_bool) == Some(true)
        && v.as_object().is_some_and(|o| o.len() == 1)
}

fn repor(dados: &mut Map<String, Value>, caminho: &[String], valor: &Value) {
    let Some((ultima, pais)) = caminho.split_last() else {
        return;
    };
    let mut alvo = &mut *dados;
    for chave in pais {
        if e_ausente(valor) && !alvo.get(chave).is_some_and(Value::is_object) {
            return;
        }
        let entrada = alvo.entry(chave.clone()).or_insert_with(|| json!({}));
        match entrada.as_object_mut() {
            Some(m) => alvo = m,
            None => return,
        }
    }
    if e_ausente(valor) {
        alvo.remove(ultima);
        // O objeto que só existia por causa da chave sai junto, senão sobra um `{}`.
        if alvo.is_empty() && !pais.is_empty() {
            repor(dados, pais, valor);
        }
    } else {
        alvo.insert(ultima.clone(), valor.clone());
    }
}

fn re_legado() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[\\/]\.claude[\\/]hooks[\\/](roteador|continuidade)\.py\b").ok())
        .as_ref()
}

/// Gancho manual do roteador ou da continuidade (caminho do script em `command` ou `args`).
fn legado(handler: &Value) -> bool {
    let Some(re) = re_legado() else { return false };
    let mut partes = vec![handler
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()];
    if let Some(args) = handler.get("args").and_then(Value::as_array) {
        partes.extend(args.iter().map(|a| {
            a.as_str()
                .map(str::to_string)
                .unwrap_or_else(|| a.to_string())
        }));
    }
    partes.iter().any(|p| re.is_match(p))
}

fn contar_legados(settings: &Map<String, Value>) -> usize {
    let Some(eventos) = settings.get("hooks").and_then(Value::as_object) else {
        return 0;
    };
    eventos
        .values()
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|g| g.get("hooks").and_then(Value::as_array))
        .flatten()
        .filter(|h| legado(h))
        .count()
}

fn plugin_habilitado(settings: &Map<String, Value>) -> bool {
    let chave = format!("{PLUGIN}@{MARKETPLACE}");
    settings
        .get("enabledPlugins")
        .and_then(Value::as_object)
        .and_then(|m| m.get(&chave))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// `bin/roteador` (ou `.exe`) executável do plugin.
fn binario_do_plugin(plugin: &Path) -> Option<PathBuf> {
    ["roteador", "roteador.exe"]
        .iter()
        .map(|n| plugin.join("bin").join(n))
        .find(|c| fs::metadata(c).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

/// `hasTrustDialogAccepted` do projeto (ou de uma pasta acima) no `.claude.json`.
fn pasta_confiavel(claude_json: &Path, projeto: &Path) -> bool {
    let Ok(texto) = fs::read_to_string(claude_json) else {
        return false;
    };
    let Ok(Value::Object(dados)) = serde_json::from_str::<Value>(&texto) else {
        return false;
    };
    let Some(projetos) = dados.get("projects").and_then(Value::as_object) else {
        return false;
    };
    let alvo = projeto
        .canonicalize()
        .unwrap_or_else(|_| projeto.to_path_buf());
    alvo.ancestors().any(|p| {
        projetos
            .get(&p.display().to_string())
            .and_then(|item| item.get("hasTrustDialogAccepted"))
            .and_then(Value::as_bool)
            == Some(true)
    })
}

/// O mais recente pelo instante no nome (antes do `-pid`), não pelo pid.
fn ultimo_backup(backups: &Path) -> Option<PathBuf> {
    let entradas = fs::read_dir(backups).ok()?;
    entradas
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.join("manifesto.json").is_file())
        .max_by_key(|p| {
            let nome = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let instante = nome.split('-').next().unwrap_or("").to_string();
            let mtime = fs::metadata(p).and_then(|m| m.modified()).ok();
            (instante, mtime)
        })
}

fn ler_manifesto(pasta: &Path) -> Result<Map<String, Value>, String> {
    let manifesto = ler_json(&pasta.join("manifesto.json"))
        .map_err(|e| format!("{}: manifesto ilegível ({e})", pasta.display()))?;
    let tem = manifesto
        .get("arquivos")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty());
    if !tem {
        return Err(format!("{}: sem manifesto.json", pasta.display()));
    }
    Ok(manifesto)
}

/// Confere manifesto e TODAS as cópias antes de tocar em qualquer arquivo.
fn validar_backup(pasta: &Path, forcar: bool) -> Result<Vec<Value>, String> {
    let itens: Vec<Value> = ler_manifesto(pasta)?
        .get("arquivos")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut mudados = Vec::new();
    for item in &itens {
        if item.get("existia").and_then(Value::as_bool) == Some(true) {
            let copia = pasta.join(item.get("copia").and_then(Value::as_str).unwrap_or(""));
            let esperado = item.get("sha256").and_then(Value::as_str);
            if sha256_arquivo(&copia).as_deref() != esperado {
                return Err(format!(
                    "cópia ausente ou corrompida: {} (nada foi restaurado)",
                    copia.display()
                ));
            }
        }
        if item.get("chaves").is_some_and(|c| !c.is_null()) {
            continue; // reversão por chave: mudança posterior não se perde
        }
        let original = item.get("original").and_then(Value::as_str).unwrap_or("");
        let atual = sha256_arquivo(Path::new(original));
        let depois = item.get("sha256_depois").and_then(Value::as_str);
        let antes = item.get("sha256").and_then(Value::as_str);
        if depois.is_some() && atual.as_deref() != depois && atual.as_deref() != antes {
            mudados.push(original.to_string());
        }
    }
    if !mudados.is_empty() && !forcar {
        return Err(format!(
            "mudaram depois da troca e seriam perdidos: {} (confira o diff contra o backup; --forcar restaura assim mesmo)",
            mudados.join(", ")
        ));
    }
    Ok(itens)
}

fn restaurar_inteiro(pasta: &Path, item: &Value, original: &Path) -> Result<(), String> {
    if item.get("existia").and_then(Value::as_bool) == Some(true) {
        let copia = pasta.join(item.get("copia").and_then(Value::as_str).unwrap_or(""));
        let modo = item
            .get("modo")
            .and_then(Value::as_str)
            .and_then(|m| u32::from_str_radix(m.trim_start_matches("0o"), 8).ok())
            .unwrap_or(0o600);
        let texto = fs::read_to_string(&copia).map_err(|e| format!("{}: {e}", copia.display()))?;
        gravar_atomico(original, &texto, Some(modo))
    } else if original.exists() {
        fs::remove_file(original).map_err(|e| e.to_string())
    } else {
        Ok(())
    }
}

fn restaurar(pasta: &Path, forcar: bool) -> Result<Vec<String>, String> {
    let itens = validar_backup(pasta, forcar)?;
    let mut feitos = Vec::new();
    for item in &itens {
        let original = PathBuf::from(item.get("original").and_then(Value::as_str).unwrap_or(""));
        let depois = item.get("sha256_depois").and_then(Value::as_str);
        if let Some(chaves) = item.get("chaves").and_then(Value::as_array) {
            let atual = sha256_arquivo(&original);
            if atual.as_deref() != depois && atual.is_some() {
                // Mudou depois da troca (ex.: permissões aprovadas): só as chaves da troca voltam.
                let mut dados = ler_json(&original)?;
                for chave in chaves {
                    let caminho: Vec<String> = chave
                        .get("caminho")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    repor(
                        &mut dados,
                        &caminho,
                        chave.get("antes").unwrap_or(&Value::Null),
                    );
                }
                if !dados.is_empty() || item.get("existia").and_then(Value::as_bool) == Some(true) {
                    gravar_atomico(&original, &texto_json(&dados)?, None)?;
                } else {
                    fs::remove_file(&original).map_err(|e| e.to_string())?;
                }
                feitos.push(format!("{} (só as chaves da troca)", original.display()));
                continue;
            }
        }
        restaurar_inteiro(pasta, item, &original)?;
        feitos.push(original.display().to_string());
    }
    Ok(feitos)
}

// ------------------------------------------------------------------ systemd

/// Chama o `systemctl`; `None` quando a opção pede para não mexer no sistema.
fn systemctl(o: &Opcoes, args: &[&str], verificar: bool) -> Result<Option<(bool, String)>, String> {
    if o.sem_timer || o.sem_recarregar {
        return Ok(None);
    }
    let saida = Command::new("systemctl")
        .args(args)
        .output()
        .map_err(|e| format!("systemctl: {e}"))?;
    let texto = String::from_utf8_lossy(&saida.stdout).trim().to_string();
    if verificar && !saida.status.success() {
        return Err(format!("systemctl {} falhou", args.join(" ")));
    }
    Ok(Some((saida.status.success(), texto)))
}

fn nome_timer(o: &Opcoes) -> String {
    o.unit
        .with_extension("timer")
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string()
}

fn nome_unit(o: &Opcoes) -> String {
    o.unit
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string()
}

/// Para o timer e confere o serviço depois (o timer pode disparar entre as duas coisas).
/// Devolve se o timer estava ativo.
fn parar_timer(o: &Opcoes) -> Result<bool, String> {
    let Some((_, ativo)) = systemctl(o, &["is-active", &nome_timer(o)], false)? else {
        return Ok(false);
    };
    let estava = ativo == "active";
    if estava {
        systemctl(o, &["stop", &nome_timer(o)], true)?;
    }
    if let Some((_, servico)) = systemctl(o, &["is-active", &nome_unit(o)], false)? {
        if ["active", "activating", "deactivating"].contains(&servico.as_str()) {
            if estava {
                systemctl(o, &["start", &nome_timer(o)], false)?;
            }
            return Err(format!(
                "{} está rodando agora; tente de novo em alguns minutos",
                nome_unit(o)
            ));
        }
    }
    Ok(estava)
}

/// Drop-ins da unit (`<unit>.d/*.conf`) que trocam o `ExecStart` pelo motor do plugin. Eles valem
/// mais que o arquivo da unit.
fn dropins_do_motor(o: &Opcoes) -> Vec<(PathBuf, String)> {
    let mut pasta = o.unit.clone().into_os_string();
    pasta.push(".d");
    let mut achados: Vec<(PathBuf, String)> = fs::read_dir(PathBuf::from(pasta))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "conf"))
        .filter_map(|p| {
            let exec = ultimo_exec(&fs::read_to_string(&p).ok()?)?;
            exec.contains("roteador").then_some((p, exec))
        })
        .collect();
    achados.sort();
    achados
}

/// Último `ExecStart=` não vazio de um arquivo de unit.
fn ultimo_exec(texto: &str) -> Option<String> {
    texto
        .lines()
        .rfind(|l| l.starts_with("ExecStart=") && l.len() > "ExecStart=".len())
        .map(str::to_string)
}

/// Desativa os drop-ins do motor (o systemd só lê `.conf`), guardando o conteúdo.
fn desativar_dropins(o: &Opcoes) -> Result<Vec<PathBuf>, String> {
    let mut feitos = Vec::new();
    for (caminho, _) in dropins_do_motor(o) {
        let novo = caminho.with_extension("conf.desativado");
        fs::rename(&caminho, &novo).map_err(|e| format!("{}: {e}", caminho.display()))?;
        feitos.push(novo);
    }
    Ok(feitos)
}

fn religar_timer(o: &Opcoes, estava: bool) -> Result<(), String> {
    systemctl(o, &["daemon-reload"], true)?;
    if estava {
        systemctl(o, &["start", &nome_timer(o)], true)?;
    }
    Ok(())
}

// ------------------------------------------------------------------ ações

fn reverter(o: &Opcoes) -> Result<i32, String> {
    let backups = o
        .backups
        .clone()
        .unwrap_or_else(|| config_claude().join("roteador-troca-backups"));
    let pasta = match &o.reverter {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => ultimo_backup(&backups)
            .ok_or_else(|| format!("nenhum backup em {}", backups.display()))?,
    };
    let manifesto = ler_manifesto(&pasta)?;
    let timer_estava = parar_timer(o)?;
    let resultado = restaurar(&pasta, o.forcar);
    let dropins = if resultado.is_ok() && !o.sem_timer {
        desativar_dropins(o)
    } else {
        Ok(Vec::new())
    };
    let religado = religar_timer(o, timer_estava);
    for arquivo in resultado? {
        println!("restaurado: {arquivo}");
    }
    for arquivo in dropins? {
        println!("drop-in do timer desativado: {}", arquivo.display());
    }
    religado?;
    // Só apaga o kill switch se não estava ligado antes da troca (ligado de propósito, fica).
    if manifesto.get("kill_switch_antes").and_then(Value::as_bool) != Some(true) {
        let _ = fs::remove_file(kill_switch());
    }
    println!("ganchos antigos de volta; abra uma sessão nova para conferir");
    Ok(0)
}

fn status(o: &Opcoes) -> Result<i32, String> {
    let global = o
        .settings_global
        .clone()
        .unwrap_or_else(|| config_claude().join("settings.json"));
    let projeto_cfg = o.projeto.join(".claude").join("settings.json");
    let local = o.projeto.join(".claude").join("settings.local.json");
    for (nome, caminho) in [
        ("global", &global),
        ("projeto", &projeto_cfg),
        ("local", &local),
    ] {
        let dados = ler_json(caminho)?;
        let plugin = if plugin_habilitado(&dados) {
            "habilitado"
        } else {
            "não habilitado"
        };
        println!(
            "{nome:<8} {}: {} gancho(s) manual(is); plugin {plugin}",
            caminho.display(),
            contar_legados(&dados)
        );
    }
    if !o.sem_timer && o.unit.exists() {
        let texto = fs::read_to_string(&o.unit).map_err(|e| e.to_string())?;
        let (origem, exec) = match dropins_do_motor(o).pop() {
            Some((caminho, exec)) => (caminho, exec),
            None => (
                o.unit.clone(),
                ultimo_exec(&texto).unwrap_or_else(|| "?".into()),
            ),
        };
        println!("timer    {}: {exec}", origem.display());
    }
    match binario_do_plugin(&o.plugin) {
        Some(b) => println!(
            "binário  {}: presente (ganchos do plugin pelo binário)",
            b.display()
        ),
        None => println!(
            "binário  {}: AUSENTE (o plugin não tem como rodar sem o binário)",
            o.plugin.join("bin").join("roteador").display()
        ),
    }
    let claude_json = o.claude_json.clone().unwrap_or_else(claude_json_padrao);
    let confianca = if pasta_confiavel(&claude_json, &o.projeto) {
        "sim"
    } else {
        "NÃO"
    };
    println!(
        "confiança da pasta: {confianca} ({})",
        claude_json.display()
    );
    let ks = if kill_switch().exists() {
        "LIGADO"
    } else {
        "desligado"
    };
    println!("kill switch: {ks} ({})", kill_switch().display());
    let backups = o
        .backups
        .clone()
        .unwrap_or_else(|| config_claude().join("roteador-troca-backups"));
    match ultimo_backup(&backups) {
        Some(b) => println!("último backup: {}", b.display()),
        None => println!("último backup: nenhum"),
    }
    Ok(0)
}

/// Executa `--status` ou `--reverter`. Erros viram mensagem e código 1.
pub fn comando(o: &Opcoes) -> i32 {
    let resultado = if o.status {
        status(o)
    } else if o.reverter.is_some() {
        reverter(o)
    } else {
        Err("use --status ou --reverter [PASTA]; a troca (--aplicar) já foi feita e não é mais portada".into())
    };
    match resultado {
        Ok(codigo) => codigo,
        Err(erro) => {
            eprintln!("erro: {erro}");
            1
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn repor_remove_quando_nao_existia_e_repoe_quando_existia() {
        let mut dados = json!({"statusLine": {"type": "command"}, "enabledPlugins": {"roteador@roteador-claude": true}})
            .as_object()
            .cloned()
            .unwrap_or_default();
        repor(&mut dados, &["statusLine".into()], &ausente());
        assert!(!dados.contains_key("statusLine"));
        repor(
            &mut dados,
            &["enabledPlugins".into(), "roteador@roteador-claude".into()],
            &json!(false),
        );
        assert_eq!(
            dados["enabledPlugins"]["roteador@roteador-claude"],
            json!(false)
        );
    }

    #[test]
    fn repor_remove_os_pais_que_ficaram_vazios() {
        let mut dados = json!({"enabledPlugins": {"a": true}, "extra": {"b": {"c": 1}, "d": 2}})
            .as_object()
            .cloned()
            .unwrap_or_default();
        repor(
            &mut dados,
            &["enabledPlugins".into(), "a".into()],
            &ausente(),
        );
        repor(
            &mut dados,
            &["extra".into(), "b".into(), "c".into()],
            &ausente(),
        );
        assert_eq!(Value::Object(dados), json!({"extra": {"d": 2}}));
    }

    #[test]
    fn legado_reconhece_o_script_antigo_e_nao_o_novo() {
        assert!(legado(
            &json!({"command": "python3 /x/.claude/hooks/roteador.py"})
        ));
        assert!(legado(
            &json!({"command": "p", "args": ["C:\\a\\.claude\\hooks\\continuidade.py"]})
        ));
        assert!(!legado(
            &json!({"command": "/opt/plugin/bin/roteador hook"})
        ));
    }
}
