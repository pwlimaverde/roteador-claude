//! Corpus de contrato: executa `corpus/casos.json` contra um binário `roteador`.
//!
//! Cada caso:
//!
//! - `tipo: "politica"`: entrada da política pura → decisão (`roteador politica`);
//! - `tipo: "gancho"`: estado antes + evento do Claude Code + respostas gravadas do
//!   classificador → código, saída JSON e estado depois (`roteador hook`), num projeto
//!   temporário, sem rede e sem tocar no estado real (HOME, CLAUDE_CONFIG_DIR e a
//!   continuidade também são temporários).
//!
//! A saída é normalizada (datas, durações, versões, pastas temporárias, caminho do binário,
//! inclusive nas CHAVES) e comparada com o `esperado` gravado. Para regravar depois de uma
//! mudança de contrato intencional, use `roteador-ferramentas corpus gravar` e revise o diff.

use regex::Regex;
use serde_json::{json, Map, Value};
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// Identificador de sessão usado em todos os casos.
pub const SID: &str = "s1";

/// Campos do registro (última linha do `decisoes.jsonl`) que entram no contrato.
const CAMPOS_REGISTRO: [&str; 21] = [
    "atalho",
    "modo",
    "mensagem",
    "nivel_final",
    "modelo",
    "especialista",
    "especialista_motivo",
    "skill",
    "skill_motivo",
    "escalada",
    "retomar",
    "falha",
    "comando",
    "tarefa_id",
    "tarefa_motivo",
    "tarefa_nova",
    "injetado",
    "entrega_continua",
    "herdou_de",
    "regras_injetadas",
    "entregavel_texto",
];

/// Chaves que mudam a cada execução (tempo, duração, versão, máquina, assinatura): saem da comparação.
const CHAVES_TEMPO: [&str; 18] = [
    "horario",
    "em",
    "criada_em",
    "atualizada_em",
    "detectado_em",
    "pedido_em",
    "parado_em",
    "gancho_ms",
    "jev_ms",
    "versao_motor",
    "versao_plugin",
    "maquina",
    "assinatura",
    "ultima_atividade",
    "proxima_verificacao",
    "primeira_deteccao",
    "reset_em",
    "atualizado_em",
];

/// Uma diferença entre o `esperado` gravado e o que o binário devolveu.
pub struct Diferenca {
    pub nome: String,
    pub esperado: Value,
    pub obtido: Value,
}

/// Raiz do repositório (a partir de `rust/ferramentas`).
pub fn raiz() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from("."))
}

fn repositorio() -> &'static str {
    static RAIZ: OnceLock<String> = OnceLock::new();
    RAIZ.get_or_init(|| raiz().display().to_string())
}

/// Data do ID da tarefa (`T-AAAAMMDD-NNNN`). `None` só se a expressão fixa não compilar.
fn re_data_tarefa() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"T-\d{8}-(\d{4,})").ok())
        .as_ref()
}

/// Pasta temporária apagada ao sair do escopo.
pub struct Temporario(pub PathBuf);

impl Temporario {
    /// O contador separa testes simultâneos: a hora sozinha se repete onde o relógio é grosso
    /// (Windows). Pasta que já existe é erro, nunca é dividida.
    pub fn novo(prefixo: &str) -> std::io::Result<Self> {
        static PROXIMO: AtomicU64 = AtomicU64::new(0);
        let n = PROXIMO.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let pasta = env::temp_dir().join(format!("{prefixo}{}-{nanos}-{n}", std::process::id()));
        fs::create_dir(&pasta)?;
        Ok(Self(pasta))
    }
}

impl Drop for Temporario {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn agora() -> String {
    jiff::Timestamp::now()
        .strftime("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

fn config_do_repositorio() -> Result<Map<String, Value>, String> {
    let caminho = raiz().join("config/roteador.config.json");
    let texto = fs::read_to_string(&caminho).map_err(|e| format!("{}: {e}", caminho.display()))?;
    match serde_json::from_str::<Value>(&texto).map_err(|e| e.to_string())? {
        Value::Object(m) => Ok(m),
        _ => Err("a configuração do repositório deve ser um objeto".into()),
    }
}

fn texto_do_caso<'a>(caso: &'a Value, chave: &str) -> &'a str {
    caso.get(chave).and_then(Value::as_str).unwrap_or("")
}

fn sobrepor(destino: &mut Map<String, Value>, sobre: Option<&Value>) {
    if let Some(sobre) = sobre.and_then(Value::as_object) {
        for (k, v) in sobre {
            destino.insert(k.clone(), v.clone());
        }
    }
}

/// Carrega o corpus.
pub fn carregar_casos() -> Result<Vec<Value>, String> {
    let caminho = raiz().join("corpus/casos.json");
    let texto = fs::read_to_string(&caminho).map_err(|e| format!("{}: {e}", caminho.display()))?;
    let dados: Value = serde_json::from_str(&texto).map_err(|e| e.to_string())?;
    dados["casos"]
        .as_array()
        .cloned()
        .ok_or_else(|| "o corpus não tem a lista `casos`".into())
}

/// Cria projeto e estado do caso em `base`; devolve o ambiente do processo.
pub fn montar_projeto(base: &Path, caso: &Value) -> Result<Vec<(String, String)>, String> {
    let antes = caso.get("estado_antes").cloned().unwrap_or(Value::Null);
    let projeto = base.join("projeto");
    let estado = projeto.join(".claude").join("roteador");
    let cont = base.join("continuidade");
    for pasta in [&estado, &cont, &base.join("home"), &base.join("claude")] {
        fs::create_dir_all(pasta).map_err(|e| e.to_string())?;
    }

    let mut config = config_do_repositorio()?;
    sobrepor(&mut config, caso.get("config"));
    escrever_json(&estado.join("config.json"), &Value::Object(config))?;
    let modo = antes.get("modo").and_then(Value::as_str).unwrap_or("on");
    fs::write(estado.join("modo"), format!("{modo}\n")).map_err(|e| e.to_string())?;

    let tarefas = antes
        .get("tarefas")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !tarefas.is_empty() {
        let pasta = estado.join("tarefas");
        fs::create_dir_all(&pasta).map_err(|e| e.to_string())?;
        let mut indice_tarefas = Map::new();
        for t in tarefas {
            let mut t = padrao_tarefa(t);
            let titulo = match t.get("titulo").and_then(Value::as_str) {
                Some(s) => s.to_string(),
                None => texto_do_caso(&Value::Object(t.clone()), "pedido")
                    .chars()
                    .take(80)
                    .collect(),
            };
            t.insert("titulo".into(), json!(titulo));
            let id = t
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            escrever_json(&pasta.join(format!("{id}.json")), &Value::Object(t.clone()))?;
            let especialista = t
                .get("decisao")
                .and_then(|d| d.get("especialista"))
                .cloned()
                .unwrap_or(Value::Null);
            indice_tarefas.insert(
                id,
                json!({
                    "titulo": titulo,
                    "estado": t.get("estado").cloned().unwrap_or(Value::Null),
                    "sessao": SID,
                    "sessoes": t.get("sessoes").cloned().unwrap_or(json!([])),
                    "especialista": especialista,
                    "atualizada_em": t.get("atualizada_em").cloned().unwrap_or(Value::Null),
                }),
            );
        }
        escrever_json(
            &pasta.join("indice.json"),
            &json!({"versao": 1, "contadores": {}, "tarefas": indice_tarefas}),
        )?;
    }
    if let Some(sessao) = antes.get("sessao") {
        fs::create_dir_all(estado.join("sessoes")).map_err(|e| e.to_string())?;
        escrever_json(&estado.join("sessoes").join(format!("{SID}.json")), sessao)?;
    }
    if antes.get("continuidade").is_some_and(Value::is_object) {
        let mut dados = json!({"versao": 1, "avisos": [], "relatorios": []})
            .as_object()
            .cloned()
            .unwrap_or_default();
        sobrepor(&mut dados, antes.get("continuidade"));
        escrever_json(&cont.join("estado.json"), &Value::Object(dados))?;
    }

    let respostas = base.join("respostas.json");
    let conteudo = match caso.get("falha_classificador") {
        Some(falha) => json!({"falha": falha}),
        None => json!({"respostas": caso.get("respostas").cloned().unwrap_or(json!({}))}),
    };
    escrever_json(&respostas, &conteudo)?;

    let mut ambiente = vec![
        (
            "PATH".into(),
            env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into()),
        ),
        ("HOME".into(), base.join("home").display().to_string()),
        ("LANG".into(), "C.UTF-8".into()),
        ("CLAUDE_PROJECT_DIR".into(), projeto.display().to_string()),
        (
            "CLAUDE_CONFIG_DIR".into(),
            base.join("claude").display().to_string(),
        ),
        (
            "ROTEADOR_CONTINUIDADE_DIR".into(),
            cont.display().to_string(),
        ),
        (
            "ROTEADOR_CATALOGO".into(),
            raiz().join("corpus/catalogo").display().to_string(),
        ),
        ("ROTEADOR_CLASSIFICADOR".into(), "gravado".into()),
        ("ROTEADOR_RESPOSTAS".into(), respostas.display().to_string()),
        ("ROTEADOR_MACHINE".into(), "TESTE".into()),
        (
            "ROTEADOR_CONTINUIDADE_CLAUDE".into(),
            base.join("claude-inexistente").display().to_string(),
        ),
    ];
    if let Some(origem) = antes.get("origem").and_then(Value::as_str) {
        ambiente.push(("ROTEADOR_CONTINUIDADE_ORIGEM".into(), origem.into()));
    }
    Ok(ambiente)
}

/// Campos padrão de uma tarefa do estado.
fn padrao_tarefa(t: Value) -> Map<String, Value> {
    let agora = agora();
    let mut base = json!({
        "estado": "em_andamento",
        "sessoes": [SID],
        "sessao_origem": SID,
        "subagentes": [],
        "historico": [],
        "execucao_slug": null,
        "decisao": {},
        "criada_em": agora,
        "atualizada_em": agora,
    })
    .as_object()
    .cloned()
    .unwrap_or_default();
    sobrepor(&mut base, Some(&t));
    base
}

fn escrever_json(caminho: &Path, valor: &Value) -> Result<(), String> {
    let texto = serde_json::to_string(valor).map_err(|e| e.to_string())?;
    fs::write(caminho, texto).map_err(|e| format!("{}: {e}", caminho.display()))
}

fn ler_json(caminho: &Path) -> Option<Value> {
    fs::read_to_string(caminho)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
}

/// Valor preenchido? (nulo, falso, zero e vazio não contam)
fn verdadeiro(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

fn filtrar_campos(origem: &Map<String, Value>) -> Map<String, Value> {
    CAMPOS_REGISTRO
        .iter()
        .filter_map(|k| origem.get(*k).map(|v| ((*k).to_string(), v.clone())))
        .collect()
}

/// Estado depois, só com o que é contrato.
fn fotografar(base: &Path) -> Value {
    let estado = base.join("projeto/.claude/roteador");
    let mut foto = Map::new();

    let decisoes = fs::read_to_string(estado.join("decisoes.jsonl")).unwrap_or_default();
    if let Some(Value::Object(linha)) = decisoes
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .and_then(|l| serde_json::from_str::<Value>(l).ok())
    {
        foto.insert("registro".into(), Value::Object(filtrar_campos(&linha)));
    }

    if let Some(Value::Object(sessao)) =
        ler_json(&estado.join("sessoes").join(format!("{SID}.json")))
    {
        if !sessao.is_empty() {
            let mut saida = Map::new();
            for k in ["tarefa_corrente", "skills_indicadas"] {
                if verdadeiro(sessao.get(k)) {
                    saida.insert(k.into(), sessao[k].clone());
                }
            }
            if let Some(Value::Object(ultima)) =
                sessao.get("ultima").filter(|v| verdadeiro(Some(v)))
            {
                saida.insert("ultima".into(), Value::Object(filtrar_campos(ultima)));
            }
            foto.insert("sessao".into(), Value::Object(saida));
        }
    }

    let mut tarefas = Map::new();
    if let Ok(entradas) = fs::read_dir(estado.join("tarefas")) {
        let mut arquivos: Vec<PathBuf> = entradas
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("T-") && n.ends_with(".json"))
            })
            .collect();
        arquivos.sort();
        for arquivo in arquivos {
            let t = ler_json(&arquivo).unwrap_or(json!({}));
            let id = t
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let subagentes: Vec<Value> = t
                .get("subagentes")
                .and_then(Value::as_array)
                .map(|lista| {
                    lista
                        .iter()
                        .map(|s| {
                            ["agent_id", "agent_type", "modelo", "estado", "resumo"]
                                .iter()
                                .map(|k| {
                                    ((*k).to_string(), s.get(*k).cloned().unwrap_or(Value::Null))
                                })
                                .collect::<Map<String, Value>>()
                                .into()
                        })
                        .collect()
                })
                .unwrap_or_default();
            tarefas.insert(
                id,
                json!({
                    "titulo": t.get("titulo").cloned().unwrap_or(Value::Null),
                    "estado": t.get("estado").cloned().unwrap_or(Value::Null),
                    "decisao": t.get("decisao").cloned().unwrap_or(Value::Null),
                    "execucao_slug": t.get("execucao_slug").cloned().unwrap_or(Value::Null),
                    "subagentes": subagentes,
                }),
            );
        }
    }
    if !tarefas.is_empty() {
        foto.insert("tarefas".into(), Value::Object(tarefas));
    }

    let cont = ler_json(&base.join("continuidade/estado.json"));
    if let Some(sessao) = cont
        .as_ref()
        .and_then(|c| c.get("sessoes"))
        .and_then(|s| s.get(SID))
        .filter(|s| verdadeiro(Some(s)))
    {
        let mut saida = Map::new();
        for k in ["situacao", "tarefa_corrente", "tarefa_no_limite"] {
            if let Some(v) = sessao.get(k).filter(|v| !v.is_null()) {
                saida.insert(k.into(), v.clone());
            }
        }
        if let Some(limite) = sessao.get("limite").filter(|v| verdadeiro(Some(v))) {
            let mut lim = Map::new();
            for k in ["erro", "tarefa_id"] {
                if verdadeiro(limite.get(k)) {
                    lim.insert(k.into(), limite[k].clone());
                }
            }
            saida.insert("limite".into(), Value::Object(lim));
        }
        foto.insert("continuidade".into(), Value::Object(saida));
    }

    Value::Object(foto)
}

/// Troca `caminho` por `marca` em qualquer forma em que o motor o escreva. No Windows o mesmo
/// caminho aparece com `\\` ou `/`, com o prefixo `\\\\?\\` e com o nome curto (`RUNNER~1`) ou longo.
fn trocar_caminho(texto: &str, caminho: &str, marca: &str) -> String {
    if !cfg!(windows) {
        return texto.replace(caminho, marca);
    }
    let real = Path::new(caminho)
        .canonicalize()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| caminho.to_string());
    let mut formas: Vec<String> = [caminho, real.as_str()]
        .iter()
        .flat_map(|f| {
            let curta = f.trim_start_matches(r"\\?\").to_string();
            let barras = curta.replace('\\', "/");
            [f.to_string(), curta, barras]
        })
        .collect();
    formas.sort_by_key(|f| std::cmp::Reverse(f.len()));
    formas
        .iter()
        .fold(texto.to_string(), |s, f| s.replace(f.as_str(), marca))
}

/// Tira o que muda a cada execução: datas, durações, versões, a data do ID da tarefa, as pastas
/// temporárias e o caminho do binário. Vale também para as CHAVES.
pub fn normalizar(valor: &Value, base: Option<&str>, binario: &str) -> Value {
    let limpar = |s: &str| -> String {
        let mut s = s.to_string();
        if let Some(b) = base {
            s = trocar_caminho(&s, b, "<base>");
        }
        if !binario.is_empty() {
            s = trocar_caminho(&s, binario, "<bin>");
        }
        // O catálogo sintético mora no repositório: o caminho dele muda de máquina para máquina.
        s = trocar_caminho(&s, repositorio(), "<repo>");
        if cfg!(windows) && ["<base>", "<bin>", "<repo>"].iter().any(|m| s.contains(m)) {
            s = s.replace('\\', "/");
        }
        match re_data_tarefa() {
            Some(re) => re.replace_all(&s, "T-<dia>-$1").into_owned(),
            None => s,
        }
    };
    match valor {
        Value::Object(m) => {
            let mut ordenado: Vec<(String, Value)> = m
                .iter()
                .filter(|(k, _)| !CHAVES_TEMPO.contains(&k.as_str()))
                .map(|(k, v)| (limpar(k), normalizar(v, base, binario)))
                .collect();
            ordenado.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(ordenado.into_iter().collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(|v| normalizar(v, base, binario)).collect()),
        Value::String(s) => Value::String(limpar(s)),
        outro => outro.clone(),
    }
}

/// Executa o binário com a entrada em stdin: (código, stdout, stderr).
pub fn executar(
    motor: &Path,
    args: &[&str],
    entrada: &str,
    ambiente: &[(String, String)],
    cwd: Option<&Path>,
) -> Result<(i32, String, String), String> {
    let mut comando = Command::new(motor);
    comando
        .args(args)
        .env_clear()
        // O binário de release procuraria versão nova no início da sessão.
        .env("ROTEADOR_ATUALIZACAO", "desligada")
        .envs(ambiente.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(pasta) = cwd {
        comando.current_dir(pasta);
    }
    let mut filho = comando
        .spawn()
        .map_err(|e| format!("{}: {e}", motor.display()))?;
    if let Some(mut stdin) = filho.stdin.take() {
        // Um processo que não lê stdin pode fechar o tubo antes; isso não é erro do caso.
        let _ = stdin.write_all(entrada.as_bytes());
    }
    let saida = filho.wait_with_output().map_err(|e| e.to_string())?;
    Ok((
        saida.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&saida.stdout).into_owned(),
        String::from_utf8_lossy(&saida.stderr).into_owned(),
    ))
}

/// Interpreta a saída como JSON: vazia vira `null`; inválida vira `erro_saida` (300 caracteres).
pub fn saida_json(bruta: &str) -> Value {
    let texto = bruta.trim();
    if texto.is_empty() {
        return Value::Null;
    }
    serde_json::from_str(texto).unwrap_or_else(|_| {
        let inicio: String = texto.chars().take(300).collect();
        json!({"erro_saida": inicio})
    })
}

/// Roda um caso contra `motor` e devolve o resultado normalizado.
pub fn rodar(caso: &Value, motor: &Path) -> Result<Value, String> {
    let binario = motor.display().to_string();
    if texto_do_caso(caso, "tipo") == "politica" {
        let mut config = config_do_repositorio()?;
        sobrepor(&mut config, caso.get("config"));
        let mut entrada = Map::new();
        entrada.insert("config".into(), Value::Object(config));
        for k in [
            "respostas",
            "texto",
            "anterior",
            "nivel_forcado",
            "skill_forcada",
            "fase_skill",
            "falha",
        ] {
            if let Some(v) = caso.get(k) {
                entrada.insert(k.into(), v.clone());
            }
        }
        let ambiente = vec![
            (
                "PATH".into(),
                env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into()),
            ),
            ("LANG".into(), "C.UTF-8".into()),
        ];
        let texto = serde_json::to_string(&Value::Object(entrada)).map_err(|e| e.to_string())?;
        let (codigo, saida, _) = executar(motor, &["politica"], &texto, &ambiente, None)?;
        return Ok(normalizar(
            &json!({"codigo": codigo, "decisao": saida_json(&saida)}),
            None,
            &binario,
        ));
    }

    let temp = Temporario::novo("roteador-corpus-").map_err(|e| e.to_string())?;
    let base = temp.0.clone();
    let ambiente = montar_projeto(&base, caso)?;
    let projeto = base.join("projeto");
    let mut evento = Map::new();
    evento.insert("session_id".into(), json!(SID));
    evento.insert("cwd".into(), json!(projeto.display().to_string()));
    sobrepor(&mut evento, caso.get("evento"));
    let evento_texto = serde_json::to_string(&Value::Object(evento)).map_err(|e| e.to_string())?;
    let (codigo, saida, stderr) =
        executar(motor, &["hook"], &evento_texto, &ambiente, Some(&projeto))?;
    let mut resultado = Map::new();
    resultado.insert("codigo".into(), json!(codigo));
    resultado.insert("saida".into(), saida_json(&saida));
    resultado.insert("estado".into(), fotografar(&base));
    let evento_nome = caso
        .get("evento")
        .and_then(|e| e.get("hook_event_name"))
        .and_then(Value::as_str);
    if evento_nome == Some("FileChanged") && codigo == 2 {
        resultado.insert("stderr".into(), json!(stderr));
    }
    let base_texto = base.display().to_string();
    Ok(normalizar(
        &Value::Object(resultado),
        Some(&base_texto),
        &binario,
    ))
}

/// Casos (opcionalmente filtrados por tipo e por nome) que o binário não reproduz.
pub fn conferir(
    motor: &Path,
    so: Option<&str>,
    nomes: &[String],
) -> Result<Vec<Diferenca>, String> {
    let mut diferencas = Vec::new();
    for caso in carregar_casos()? {
        if !selecionado(&caso, so, nomes) {
            continue;
        }
        let esperado = caso.get("esperado").cloned().unwrap_or(Value::Null);
        let obtido = rodar(&caso, motor)?;
        if obtido != esperado {
            diferencas.push(Diferenca {
                nome: texto_do_caso(&caso, "nome").to_string(),
                esperado,
                obtido,
            });
        }
    }
    Ok(diferencas)
}

/// Quantos casos passam pelo filtro.
pub fn contar(so: Option<&str>, nomes: &[String]) -> Result<usize, String> {
    Ok(carregar_casos()?
        .iter()
        .filter(|c| selecionado(c, so, nomes))
        .count())
}

fn selecionado(caso: &Value, so: Option<&str>, nomes: &[String]) -> bool {
    so.is_none_or(|t| texto_do_caso(caso, "tipo") == t)
        && (nomes.is_empty() || nomes.iter().any(|n| n == texto_do_caso(caso, "nome")))
}

/// Regrava `esperado` de todos os casos com a saída do `motor`; devolve quantos casos.
pub fn gravar(motor: &Path) -> Result<usize, String> {
    let caminho = raiz().join("corpus/casos.json");
    let texto = fs::read_to_string(&caminho).map_err(|e| e.to_string())?;
    let mut dados: Value = serde_json::from_str(&texto).map_err(|e| e.to_string())?;
    let total;
    {
        let casos = dados
            .get_mut("casos")
            .and_then(Value::as_array_mut)
            .ok_or("o corpus não tem a lista `casos`")?;
        for caso in casos.iter_mut() {
            let resultado = rodar(caso, motor)?;
            if let Value::Object(m) = caso {
                m.insert("esperado".into(), resultado);
            }
        }
        total = casos.len();
    }
    // Mesmo formato do arquivo: indentação de 1 espaço, UTF-8 sem escapes.
    let mut saida = Vec::new();
    let formatador = serde_json::ser::PrettyFormatter::with_indent(b" ");
    let mut ser = serde_json::Serializer::with_formatter(&mut saida, formatador);
    serde::Serialize::serialize(&dados, &mut ser).map_err(|e| e.to_string())?;
    saida.push(b'\n');
    fs::write(&caminho, saida).map_err(|e| e.to_string())?;
    Ok(total)
}
