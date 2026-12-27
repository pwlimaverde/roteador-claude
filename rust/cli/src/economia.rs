//! Economia de tokens da sessão principal, sem comando manual:
//!
//! - **Compactação por tamanho:** grava o limite do Claude Code no mesmo lugar do `/autocompact`
//!   (`modelSettings.<modelo>.autoCompactWindow` do `settings.json` do usuário).
//! - **Resumo que preserva as tarefas:** no `PreCompact`, a saída vira instrução do resumo.
//! - **Resposta direta:** pergunta simples, em modelo igual ou superior ao do nível e com a
//!   sessão dentro do teto, é respondida nela mesma (o `>>` automático); abrir um subagente custaria mais.

use crate::armazem::{gravar_json, gravar_json_recuo, ler_json};
use crate::caminhos::Caminhos;
use crate::continuidade::Continuidade;
use crate::{status, tarefas};
use roteador_nucleo::json::{campo, texto_simples};
use roteador_nucleo::politica;
use serde_json::{json, Map, Value};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Dispara uns 33 mil tokens antes. O limite do modelo vale também para subagentes e outras sessões
/// nele: mudar aqui muda o de todos.
const COMPACTAR_PADRAO: u64 = 200_000;
const DIRETO_PADRAO: u64 = 200_000;
/// `economia.sessao_nova_acima_de`: acima disto, um assunto novo rende a sugestão de outra sessão.
const SESSAO_NOVA_PADRAO: u64 = 100_000;
/// Abaixo disso nem a abertura da sessão cabe; pega também `80` escrito no lugar de `80k`.
const DIRETO_MINIMO: u64 = 10_000;
const MODELO_PADRAO: &str = "claude-opus-5-6";
/// Limites aceitos pelo Claude Code.
const JANELA: std::ops::RangeInclusive<u64> = 100_000..=1_000_000;
/// O Claude Code corta as instruções do resumo em 10 mil caracteres.
const TAREFAS_NO_RESUMO: usize = 20;
const CAUDA: u64 = 1 << 20;
const ARQUIVO: &str = "economia.json";
const AMBIENTE: &str = "CLAUDE_CODE_AUTO_COMPACT_WINDOW";

fn da_config<'a>(config: &'a Value, chave: &str) -> &'a Value {
    campo(campo(config, "economia"), chave)
}

/// `130k`, `1M`, `130000` ou `130` (milhares), como o `/autocompact`.
fn ler_tokens(texto: &str) -> Option<u64> {
    let t = texto.trim().to_lowercase();
    let (numero, fator) = match (t.strip_suffix('k'), t.strip_suffix('m')) {
        (Some(n), _) => (n, 1_000),
        (_, Some(n)) => (n, 1_000_000),
        _ => (t.as_str(), 1),
    };
    let n: u64 = numero.parse().ok()?;
    let fator = if fator == 1 && (100..=1000).contains(&n) {
        1_000
    } else {
        fator
    };
    n.checked_mul(fator)
}

/// Modelo recomendado para a sessão principal; não o troca, só diz onde gravar o limite.
pub fn modelo_coordenador(config: &Value) -> &str {
    da_config(config, "modelo_coordenador")
        .as_str()
        .filter(|m| !m.is_empty())
        .unwrap_or(MODELO_PADRAO)
}

// ---------------------------------------------------------------- compactação

/// `settings.json` do usuário; um link simbólico é seguido, para a troca atômica não o desfazer.
fn arquivo_usuario(c: &Caminhos) -> PathBuf {
    let p = c.claude_usuario.join("settings.json");
    fs::canonicalize(&p).unwrap_or(p)
}

/// A chave de `modelSettings` vale para o modelo? O Claude Code trata como a mesma entrada o
/// apelido (`opus`), o sufixo `[1m]`, a data e o prefixo do provedor.
fn chave_do_modelo(chave: &str, modelo: &str) -> bool {
    let chave = chave.to_lowercase();
    let base = chave.trim_end_matches("[1m]");
    base.contains(modelo) || (politica::FAMILIAS.contains(&base) && modelo.contains(base))
}

/// Limite já escolhido que vale para o modelo: a chave dele, uma variante dela ou o limite geral,
/// no topo do arquivo, nesta ordem.
fn janela_salva(c: &Caminhos, modelo: &str) -> Option<Value> {
    let ajustes = ler_json(&arquivo_usuario(c))?;
    let por_modelo = campo(&ajustes, "modelSettings");
    let variantes = por_modelo
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| chave_do_modelo(k, modelo))
        .map(|(_, v)| v);
    std::iter::once(campo(por_modelo, modelo))
        .chain(variantes)
        .chain(std::iter::once(&ajustes))
        .map(|v| campo(v, "autoCompactWindow"))
        .find(|v| !v.is_null())
        .cloned()
}

/// Muda um arquivo de ajustes do Claude Code e mantém o resto. Um arquivo ilegível nunca é trocado
/// por um novo: ele guarda os ajustes da pessoa.
pub fn mudar_ajustes(
    arquivo: &Path,
    mudar: impl Fn(&mut Map<String, Value>) -> Result<(), String>,
) -> Result<(), String> {
    let erro = |e: String| format!("{}: {e}", arquivo.display());
    let ler = || match fs::read_to_string(arquivo) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        outro => outro.map_err(|e| erro(e.to_string())),
    };
    // O Claude Code grava no mesmo arquivo: se ele mudou desde a leitura, refaz sobre o novo.
    let mut texto = ler()?;
    for _ in 0..5 {
        let mut ajustes: Map<String, Value> = if texto.trim().is_empty() {
            Map::new()
        } else {
            serde_json::from_str(&texto)
                .map_err(|e| erro(format!("não é um objeto JSON válido ({e})")))?
        };
        mudar(&mut ajustes).map_err(erro)?;
        let agora = ler()?;
        if agora == texto {
            return gravar_json_recuo(arquivo, &Value::Object(ajustes), 2)
                .map_err(|e| erro(e.to_string()));
        }
        texto = agora;
    }
    Err(erro("mudou durante a gravação; tente de novo".into()))
}

fn gravar_janela(c: &Caminhos, modelo: &str, valor: Value) -> Result<(), String> {
    mudar_ajustes(&arquivo_usuario(c), |ajustes| {
        ajustes
            .entry("modelSettings")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .and_then(|m| m.entry(modelo).or_insert_with(|| json!({})).as_object_mut())
            .ok_or("`modelSettings` fora do formato")?
            .insert("autoCompactWindow".into(), valor.clone());
        Ok(())
    })
}

/// Limites gerais do `settings.json`: (chave do Claude Code, chave de `economia`, padrão, faixa).
/// A janela sem modelo vale para todos os que não têm a sua, inclusive nos subagentes.
const LIMITES: [(&str, &str, u64, std::ops::RangeInclusive<u64>); 2] = [
    (
        "autoCompactWindow",
        "compactar_subagentes_em",
        200_000,
        JANELA,
    ),
    (
        "bashOutputMaxChars",
        "saida_de_comando_max",
        12_000,
        4_000..=128_000,
    ),
];

/// Grava os limites que a pessoa ainda não escolheu; 0 na configuração não mexe.
fn aplicar_limites(c: &Caminhos, config: &Value) {
    let arquivo = arquivo_usuario(c);
    let atuais = ler_json(&arquivo).unwrap_or(Value::Null);
    for (chave, nossa, padrao, faixa) in LIMITES {
        let alvo = match da_config(config, nossa) {
            Value::Null => padrao,
            v => match v.as_u64() {
                Some(0) => continue,
                Some(n) if faixa.contains(&n) => n,
                _ => {
                    eprintln!(
                        "economia.{nossa} ignorado ({v}): use de {} a {}, ou 0 para não mexer",
                        faixa.start(),
                        faixa.end()
                    );
                    continue;
                }
            },
        };
        if !campo(&atuais, chave).is_null() {
            continue;
        }
        let gravou = mudar_ajustes(&arquivo, |a| {
            a.entry(chave).or_insert(json!(alvo));
            Ok(())
        });
        match gravou {
            Ok(()) => println!("{chave}: {alvo} em {}", arquivo.display()),
            Err(e) => eprintln!("{chave} não configurado: {e}"),
        }
    }
}

fn descrever(v: Option<&Value>) -> String {
    match v {
        Some(Value::Number(n)) => format!("{n} tokens"),
        Some(v) => texto_simples(v),
        None => "padrão do Claude Code".into(),
    }
}

/// Ao instalar e ao ligar o modo `on`: aplica os limites da configuração que a pessoa ainda não
/// escolheu. O do modelo vem antes: um limite geral já gravado conta como escolha dela.
pub fn ao_ligar(c: &Caminhos, config: &Value) {
    limite_do_modelo(c, config);
    aplicar_limites(c, config);
}

fn limite_do_modelo(c: &Caminhos, config: &Value) {
    let alvo = match da_config(config, "compactar_em") {
        Value::Null => COMPACTAR_PADRAO,
        v => match v.as_u64().filter(|n| JANELA.contains(n)) {
            Some(n) => n,
            None => {
                if v.as_u64() != Some(0) {
                    eprintln!(
                        "economia.compactar_em ignorado ({v}): use de 100000 a 1000000, ou 0 para não mexer"
                    );
                }
                return;
            }
        },
    };
    let modelo = modelo_coordenador(config);
    if let Some(salvo) = janela_salva(c, modelo) {
        // Só o valor escrito no `config.json` conta como pedido; o padrão cede em silêncio.
        if !da_config(config, "compactar_em").is_null() && salvo.as_u64() != Some(alvo) {
            println!(
                "economia.compactar_em ({alvo}) não foi aplicado a {modelo}: já vale o limite \
                 {} do Claude Code. Para trocar, use `/roteador:roteador compactar {alvo}`.",
                descrever(Some(&salvo))
            );
        }
        return;
    }
    match gravar_janela(c, modelo, json!(alvo)) {
        Ok(()) => println!(
            "Compactação automática de {modelo}: limite de {alvo} tokens (mude com `/roteador:roteador compactar <tokens|auto>`)."
        ),
        Err(e) => eprintln!("compactação automática não configurada: {e}"),
    }
}

/// `modo compactar <tokens|auto>`.
pub fn compactar(c: &Caminhos, config: &Value, valor: Option<&str>) -> i32 {
    let modelo = modelo_coordenador(config);
    if let Some(texto) = valor {
        let novo = if texto.eq_ignore_ascii_case("auto") {
            json!("auto")
        } else {
            match ler_tokens(texto).filter(|n| JANELA.contains(n)) {
                Some(n) => json!(n),
                None => {
                    eprintln!("erro: use `auto` ou de 100k a 1M (ex.: 130k)");
                    return 1;
                }
            }
        };
        if let Err(e) = gravar_janela(c, modelo, novo) {
            eprintln!("erro: {e}");
            return 1;
        }
    }
    println!("{}", linha_compactar(c, config));
    0
}

fn linha_compactar(c: &Caminhos, config: &Value) -> String {
    let modelo = modelo_coordenador(config);
    let aviso = match std::env::var(AMBIENTE) {
        Ok(v) if !v.trim().is_empty() => format!(" (a variável {AMBIENTE}={v} prevalece)"),
        _ => String::new(),
    };
    format!(
        "compactar: {} em {modelo}{aviso}",
        descrever(janela_salva(c, modelo).as_ref())
    )
}

// ------------------------------------------------------------ resposta direta

/// Troca uma escolha do `/roteador:roteador`, mantendo as outras.
fn guardar(c: &Caminhos, chave: &str, valor: Value) -> std::io::Result<()> {
    let arquivo = c.estado.join(ARQUIVO);
    let mut v = ler_json(&arquivo).unwrap_or_else(|| json!({}));
    v[chave] = valor;
    gravar_json(&arquivo, &v)
}

/// Quem compacta: o Jev (padrão, `compactador.rs`) ou só o resumo do Claude Code.
pub fn usa_jev(c: &Caminhos, config: &Value) -> bool {
    let escolha = ler_json(&c.estado.join(ARQUIVO))
        .map(|v| campo(&v, "compactador").clone())
        .filter(|v| !v.is_null())
        .unwrap_or_else(|| da_config(config, "compactador").clone());
    escolha.as_str() != Some("claude")
}

/// `modo compactador <jev|claude>`.
pub fn compactador(c: &Caminhos, config: &Value, valor: Option<&str>) -> i32 {
    if let Some(texto) = valor {
        let novo = texto.to_lowercase();
        if !["jev", "claude"].contains(&novo.as_str()) {
            eprintln!("erro: use `jev` ou `claude`");
            return 1;
        }
        if let Err(e) = guardar(c, "compactador", json!(novo)) {
            eprintln!("erro: {e}");
            return 1;
        }
    }
    println!("{}", linha_compactador(c, config));
    0
}

fn linha_compactador(c: &Caminhos, config: &Value) -> String {
    if usa_jev(c, config) {
        "compactador: jev (sem resumo; o do Claude Code entra se não compensar)".into()
    } else {
        "compactador: claude (resumo)".into()
    }
}

fn teto_da_config(config: &Value) -> u64 {
    da_config(config, "direto_ate_tokens")
        .as_u64()
        .unwrap_or(DIRETO_PADRAO)
}

/// Tamanho da conversa a partir do qual um assunto novo rende a sugestão de outra sessão; 0 desliga.
pub fn conversa_grande(config: &Value, entrada: &Value) -> Option<u64> {
    let teto = da_config(config, "sessao_nova_acima_de")
        .as_u64()
        .unwrap_or(SESSAO_NOVA_PADRAO);
    let (_, tokens) = uso(Path::new(campo(entrada, "transcript_path").as_str()?))?;
    (teto > 0 && tokens > teto).then_some(tokens)
}

/// Teto da sessão para responder direto; 0 desliga. O `/roteador:roteador direto` vale sobre a config.
fn teto_direto(c: &Caminhos, config: &Value) -> u64 {
    ler_json(&c.estado.join(ARQUIVO))
        .and_then(|v| campo(&v, "direto_ate_tokens").as_u64())
        .unwrap_or_else(|| teto_da_config(config))
}

/// `modo direto <tokens|on|off>`.
pub fn direto(c: &Caminhos, config: &Value, valor: Option<&str>) -> i32 {
    if let Some(texto) = valor {
        let novo = match texto.to_lowercase().as_str() {
            "off" | "0" => json!(0),
            // Volta ao valor da configuração; se ela desliga, ao padrão.
            "on" if teto_da_config(config) > 0 => Value::Null,
            "on" => json!(DIRETO_PADRAO),
            t => json!(ler_tokens(t).filter(|n| (DIRETO_MINIMO..=*JANELA.end()).contains(n))),
        };
        let valido = !novo.is_null() || texto.eq_ignore_ascii_case("on");
        if !valido {
            eprintln!("erro: use `on`, `off` ou de 10k a 1M (ex.: 80k)");
            return 1;
        }
        if let Err(e) = guardar(c, "direto_ate_tokens", novo) {
            eprintln!("erro: {e}");
            return 1;
        }
    }
    println!("{}", linha_direto(c, config));
    0
}

fn linha_direto(c: &Caminhos, config: &Value) -> String {
    match teto_direto(c, config) {
        0 => "direto: desligado".into(),
        n => format!("direto: perguntas simples com a sessão até {n} tokens"),
    }
}

pub fn linhas_status(c: &Caminhos, config: &Value) -> String {
    format!(
        "{}\n{}\n{}",
        linha_compactar(c, config),
        linha_compactador(c, config),
        linha_direto(c, config)
    )
}

/// Modelo e tokens de contexto da sessão, pelo fim da transcrição.
pub fn uso(transcricao: &Path) -> Option<(String, u64)> {
    let mut arquivo = File::open(transcricao).ok()?;
    let tamanho = arquivo.metadata().ok()?.len();
    arquivo
        .seek(SeekFrom::Start(tamanho.saturating_sub(CAUDA)))
        .ok()?;
    let mut bytes = Vec::new();
    arquivo.take(CAUDA).read_to_end(&mut bytes).ok()?;
    let texto = String::from_utf8_lossy(&bytes);
    let mut compactado = None;
    for linha in texto.lines().rev() {
        // `/model` depois da última resposta: o modelo em uso já não é o registrado.
        if linha.contains("<command-name>/model</command-name>") {
            return None;
        }
        let eh_uso = linha.contains("\"usage\"");
        if !eh_uso && !linha.contains("compact_boundary") {
            continue;
        }
        let Ok(r) = serde_json::from_str::<Value>(linha) else {
            continue;
        };
        if campo(&r, "isSidechain").as_bool() == Some(true) {
            continue;
        }
        if campo(&r, "subtype").as_str() == Some("compact_boundary") {
            // Depois de compactar, o uso da resposta anterior não vale mais.
            let depois = campo(campo(&r, "compactMetadata"), "postTokens").as_u64()?;
            compactado = compactado.or(Some(depois));
            continue;
        }
        let mensagem = campo(&r, "message");
        let u = campo(mensagem, "usage");
        let modelo = campo(mensagem, "model").as_str().unwrap_or("");
        // `<synthetic>`: mensagem de erro do próprio Claude Code, com uso zerado.
        if campo(&r, "type").as_str() != Some("assistant")
            || !u.is_object()
            || modelo.starts_with('<')
        {
            continue;
        }
        let soma = [
            "input_tokens",
            "cache_creation_input_tokens",
            "cache_read_input_tokens",
            "output_tokens",
        ]
        .iter()
        .filter_map(|k| campo(u, k).as_u64())
        .sum();
        return Some((modelo.to_string(), compactado.unwrap_or(soma)));
    }
    None
}

/// Vale responder na própria sessão? Só pergunta (entregável em texto) de nível simples, com a
/// sessão dentro do teto e em modelo igual ou superior ao da decisão. Sem saber o uso, não vale.
pub fn vale_direto(c: &Caminhos, config: &Value, entrada: &Value, d: &Map<String, Value>) -> bool {
    let teto = teto_direto(c, config);
    let texto = |k: &str| d.get(k).and_then(Value::as_str).unwrap_or("");
    if teto == 0
        || texto("nivel_final") != "simples"
        || d.get("entregavel_texto") != Some(&json!(true))
        || d.get("falha")
            .is_some_and(roteador_nucleo::json::verdadeiro)
    {
        return false;
    }
    campo(entrada, "transcript_path")
        .as_str()
        .filter(|t| !t.is_empty())
        .and_then(|t| uso(Path::new(t)))
        .is_some_and(|(modelo, tokens)| {
            tokens <= teto && politica::modelo_atende(&modelo, texto("modelo"))
        })
}

/// Aviso sobre os subagentes da tarefa sem fim registrado. O fim pode ter se perdido: o texto diz
/// o que consta, não que ele está rodando. Fora da resposta direta (`direta` falso), o contexto já
/// manda usar SendMessage, e o aviso só sai se há quem não possa recebê-lo agora; aí cita também
/// os livres, porque a linha geral dá lugar a ele.
pub fn aviso_em_andamento(
    c: &Caminhos,
    sid: &str,
    tarefa: Option<&Value>,
    direta: bool,
) -> Option<String> {
    let ids: Vec<String> = campo(tarefa?, "subagentes")
        .as_array()?
        .iter()
        .filter(|s| campo(s, "estado").as_str() != Some("completed"))
        .filter_map(|s| campo(s, "agent_id").as_str())
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect();
    if ids.is_empty() {
        return None;
    }
    let parados = Continuidade::nova(c).sem_mensagem(sid, &ids);
    let livres: Vec<String> = ids
        .iter()
        .filter(|id| !parados.iter().any(|(p, _)| p == *id))
        .map(|id| format!("`{id}`"))
        .collect();
    let mut linhas = Vec::new();
    if (direta || !parados.is_empty()) && !livres.is_empty() {
        linhas.push(format!(
            "[subagente] Consta como em andamento nesta tarefa: {} (o fim pode não ter sido \
             registrado). Instrução ou trabalho para ele vai por SendMessage com esse agent_id, sem \
             abrir outro; só abra outro se ele não puder ser retomado.",
            livres.join(", ")
        ));
    }
    linhas.extend(
        parados
            .iter()
            .map(|(id, motivo)| format!("[subagente] `{id}`: {motivo}.")),
    );
    (!linhas.is_empty()).then(|| linhas.join("\n"))
}

// ------------------------------------------------------------------ PreCompact

/// Instruções do resumo: o que a sessão principal precisa para continuar as tarefas.
pub fn instrucoes_do_resumo(c: &Caminhos, config: &Value, entrada: &Value) -> String {
    let sid = campo(entrada, "session_id").as_str().unwrap_or("");
    // Com `agent_id`, quem compacta é um subagente: a lista de tarefas não é dele.
    if matches!(status::ler_modo(c, config).as_str(), "off" | "sombra")
        || !campo(entrada, "agent_id").is_null()
    {
        return String::new();
    }
    let mut linhas = vec![
        "Preserve no resumo: pedidos do usuário ainda sem resposta, decisões e restrições dadas por \
         ele, arquivos alterados, pendências e o resultado final de cada subagente. Dispense saídas \
         de ferramentas e relatórios intermediários."
            .to_string(),
    ];
    let abertas = if sid.is_empty() {
        Vec::new()
    } else {
        tarefas::listar(&c.tarefas, Some(sid), false)
    };
    let total = abertas.len();
    if !abertas.is_empty() {
        linhas.push("Tarefas abertas nesta sessão (mantenha os identificadores exatos):".into());
    }
    for t in abertas.iter().take(TAREFAS_NO_RESUMO) {
        let id = texto_simples(campo(t, "id"));
        let completa = tarefas::ler(&c.tarefas, &id).unwrap_or(Value::Null);
        let agentes: Vec<String> = campo(&completa, "subagentes")
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .filter_map(|s| {
                let agente = campo(s, "agent_id").as_str()?;
                Some(format!(
                    "{agente} ({})",
                    campo(s, "estado").as_str().unwrap_or("?")
                ))
            })
            .take(3)
            .collect();
        let agentes = if agentes.is_empty() {
            String::new()
        } else {
            format!(" · subagentes (agent_id): {}", agentes.join(", "))
        };
        linhas.push(format!(
            "- {id}: {}{agentes}",
            campo(t, "titulo").as_str().unwrap_or("")
        ));
    }
    if total > TAREFAS_NO_RESUMO {
        linhas.push(format!(
            "- e mais {} (as mais antigas); a lista completa sai em `/roteador:tarefas`.",
            total - TAREFAS_NO_RESUMO
        ));
    }
    linhas.join("\n")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod testes {
    use super::*;

    #[test]
    fn tokens() {
        assert_eq!(ler_tokens("130k"), Some(130_000));
        assert_eq!(ler_tokens("1M"), Some(1_000_000));
        assert_eq!(ler_tokens("200"), Some(200_000));
        assert_eq!(ler_tokens("130000"), Some(130_000));
        assert_eq!(ler_tokens("x"), None);
        assert_eq!(ler_tokens("99999999999999999999k"), None);
    }

    #[test]
    fn uso_ignora_subagente_e_respeita_compactacao() {
        let p = std::env::temp_dir().join(format!("roteador-uso-{}.jsonl", std::process::id()));
        let fala = |modelo: &str, n: u64, lateral: bool| {
            json!({"type": "assistant", "isSidechain": lateral,
                "message": {"model": modelo, "usage": {"input_tokens": 1, "cache_read_input_tokens": n}}})
        };
        let grava = |l: &[Value]| {
            let t: Vec<String> = l.iter().map(Value::to_string).collect();
            fs::write(&p, t.join("\n")).unwrap();
        };
        let principal = fala("claude-haiku-5-5", 299, false);
        grava(&[
            principal.clone(),
            fala("claude-opus-5-6", 5, true),
            fala("<synthetic>", 0, false),
        ]);
        assert_eq!(uso(&p), Some(("claude-haiku-5-5".into(), 300)));
        let corte = json!({"type": "system", "subtype": "compact_boundary",
            "compactMetadata": {"preTokens": 300, "postTokens": 40}});
        grava(&[principal, corte]);
        assert_eq!(uso(&p), Some(("claude-haiku-5-5".into(), 40)));
        let troca = json!({"type": "user", "message":
            {"content": "<command-name>/model</command-name>"}});
        grava(&[fala("claude-haiku-5-5", 299, false), troca]);
        assert_eq!(uso(&p), None);
        let _ = fs::remove_file(&p);
    }
}
