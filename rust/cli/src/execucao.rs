//! Estado da execução ponta a ponta de cada tarefa (pedido → merge na dev → relatório).
//!
//! Estado da execução ponta a ponta: um JSON por execução em `<estado>/execucao/<slug>.json`
//! (ou `ROTEADOR_EXECUCAO_DIR`), histórico em `log.jsonl` na mesma pasta, gravação atômica
//! com recuo 2. A leitura (`resumo_pendentes`, `ativas`) serve ao gancho; o comando
//! `roteador execucao ...` lê e grava o mesmo estado.

use crate::armazem::{acrescentar_linha, gravar_json_recuo, texto_json};
use crate::caminhos::Caminhos;
use crate::relogio::agora;
use crate::tarefas;
use roteador_nucleo::formato;
use roteador_nucleo::json::{campo, verdadeiro};
use roteador_nucleo::mascarar::mascarar;
use roteador_nucleo::tarefas::valido;
use roteador_nucleo::tempo::escrever_iso;
use roteador_nucleo::texto::{fatiar, splitlines, strip};
use serde_json::{json, Map, Value};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const PASSOS: [&str; 10] = [
    "planejado",
    "branch_criada",
    "implementado",
    "push",
    "ci_branch",
    "review",
    "merge",
    "ci_dev",
    "deploy_dev",
    "relatorio",
];
const SITUACOES: [&str; 4] = ["em_andamento", "bloqueado", "aguardando_dono", "concluido"];
const MAX_TENTATIVAS_CI: i64 = 3;

/// `^[a-z0-9][a-z0-9-]{0,79}$`.
pub fn slug_valido(slug: &str) -> bool {
    let mut chars = slug.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit())
        && slug.len() <= 80
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn repr(texto: &str) -> String {
    format!("'{texto}'")
}

fn indice_passo(passo: &str) -> Option<usize> {
    PASSOS.iter().position(|p| *p == passo)
}

pub fn proximo(passo: Option<&str>) -> Option<&'static str> {
    match passo {
        None => Some(PASSOS[0]),
        Some(p) => indice_passo(p).and_then(|i| PASSOS.get(i + 1).copied()),
    }
}

fn arquivo(dir: &Path, slug: &str) -> Result<PathBuf, String> {
    if !slug_valido(slug) {
        return Err(format!(
            "slug inválido: {} (use kebab-case minúsculo)",
            repr(slug)
        ));
    }
    Ok(dir.join(format!("{slug}.json")))
}

/// O estado da execução (`None` sem arquivo, ilegível ou com slug inválido).
pub fn ler(dir: &Path, slug: &str) -> Option<Value> {
    let texto = fs::read_to_string(arquivo(dir, slug).ok()?).ok()?;
    serde_json::from_str(&texto).ok()
}

fn gravar(dir: &Path, estado: &mut Map<String, Value>) -> Result<(), String> {
    estado.insert("atualizado_em".into(), json!(escrever_iso(agora())));
    let slug = campo(&Value::Object(estado.clone()), "slug")
        .as_str()
        .unwrap_or("")
        .to_string();
    let destino = arquivo(dir, &slug)?;
    gravar_json_recuo(&destino, &Value::Object(estado.clone()), 2).map_err(|e| e.to_string())
}

fn registrar_log(dir: &Path, evento: &str, slug: &str, dados: &[(&str, Value)]) {
    if fs::create_dir_all(dir).is_err() {
        return;
    }
    let mut linha = Map::new();
    linha.insert("em".into(), json!(escrever_iso(agora())));
    linha.insert("evento".into(), json!(evento));
    linha.insert("slug".into(), json!(slug));
    for (k, v) in dados {
        let v = match v {
            Value::String(s) => json!(mascarar(s)),
            outro => outro.clone(),
        };
        linha.insert((*k).into(), v);
    }
    let _ = acrescentar_linha(
        &dir.join("log.jsonl"),
        &format!("{}\n", formato::compacto(&Value::Object(linha))),
    );
}

/// Todas as execuções, em ordem de nome de arquivo.
pub fn listar(dir: &Path) -> Vec<Value> {
    let Ok(entradas) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut nomes: Vec<String> = entradas
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(".json"))
        .collect();
    nomes.sort();
    nomes
        .iter()
        .filter_map(|n| fs::read_to_string(dir.join(n)).ok())
        .filter_map(|t| serde_json::from_str::<Value>(&t).ok())
        .collect()
}

fn situacao(e: &Value) -> Option<&str> {
    campo(e, "situacao").as_str()
}

pub fn pendentes(dir: &Path) -> Vec<Value> {
    listar(dir)
        .into_iter()
        .filter(|e| situacao(e) != Some("concluido"))
        .collect()
}

/// Execuções em curso (no pipeline): em andamento ou bloqueadas.
pub fn ativas(dir: &Path) -> Vec<Value> {
    listar(dir)
        .into_iter()
        .filter(|e| matches!(situacao(e), Some("em_andamento" | "bloqueado")))
        .collect()
}

/// A retomada já entregou a instrução de continuar a esta execução desde `desde`?
pub fn encaminhada_desde(estado: &Value, desde: Option<i64>) -> bool {
    let enviada = campo(campo(estado, "retomada"), "em")
        .as_str()
        .and_then(roteador_nucleo::tempo::ler_iso);
    matches!((enviada, desde), (Some(e), Some(d)) if e >= d)
}

/// Execuções que a retomada automática precisa reencaminhar a um subagente: só as
/// `em_andamento` que ainda não receberam a instrução nesta janela.
pub fn para_retomar(dir: &Path, desde: Option<i64>) -> Vec<Value> {
    listar(dir)
        .into_iter()
        .filter(|e| situacao(e) == Some("em_andamento") && !encaminhada_desde(e, desde))
        .collect()
}

/// Texto dos campos impressos no resumo.
fn t(v: &Value) -> String {
    roteador_nucleo::json::texto_simples(v)
}

/// Texto curto para o `SessionStart`; `None`: todas. As em curso nunca são cortadas.
pub fn resumo_pendentes(c: &Caminhos, limite: Option<usize>) -> String {
    let dir = c.execucao.as_path();
    let itens = pendentes(dir);
    if itens.is_empty() {
        return String::new();
    }
    let em_curso: Vec<&Value> = itens
        .iter()
        .filter(|e| situacao(e) != Some("aguardando_dono"))
        .collect();
    let mut com_dono: Vec<&Value> = itens
        .iter()
        .filter(|e| situacao(e) == Some("aguardando_dono"))
        .collect();
    let chave = |e: &&Value| match campo(e, "atualizado_em") {
        v if !verdadeiro(v) => String::new(),
        v => t(v),
    };
    com_dono.sort_by_key(|e| std::cmp::Reverse(chave(e)));
    let mut blocos = Vec::new();
    if !em_curso.is_empty() {
        let linhas: Vec<String> = em_curso
            .iter()
            .map(|e| {
                format!(
                    "- `{}` ({}): concluído `{}`, próximo `{}`, branch `{}`",
                    t(campo(e, "slug")),
                    t(campo(e, "situacao")),
                    t(campo(e, "passo_concluido")),
                    t(campo(e, "proximo_passo")),
                    t(campo(e, "branch"))
                )
            })
            .collect();
        blocos.push(format!(
            "[execução] Tarefas ponta a ponta em andamento (plano 41 §12). Antes de agir, rode \
             `{} verificar <slug>` e continue do próximo passo, \
             sem refazer push, merge ou deploy:\n{}",
            c.comando_execucao(),
            linhas.join("\n")
        ));
    }
    if !com_dono.is_empty() {
        let vagas = match limite {
            None => com_dono.len(),
            Some(l) => l.saturating_sub(em_curso.len()),
        };
        let mut linhas: Vec<String> = com_dono
            .iter()
            .take(vagas)
            .map(|e| {
                format!(
                    "- `{}`: concluído `{}`, branch `{}`",
                    t(campo(e, "slug")),
                    t(campo(e, "passo_concluido")),
                    t(campo(e, "branch"))
                )
            })
            .collect();
        if com_dono.len() > vagas {
            linhas.push(format!(
                "- … e mais {} (`execucao pendentes`)",
                com_dono.len() - vagas
            ));
        }
        blocos.push(format!(
            "[execução] {} aguardando o dono (não reabra nem refaça):\n{}",
            com_dono.len(),
            linhas.join("\n")
        ));
    }
    blocos.join("\n")
}

// ------------------------------------------------------------------ comandos
#[derive(Default)]
struct Extra {
    tarefa_id: Option<String>,
    session_id: Option<String>,
    especialista: Option<String>,
    subagente_id: Option<String>,
    modelo: Option<String>,
    fase: Option<String>,
    base_sha: Option<String>,
}

fn novo_estado(slug: &str, pedido: &str, branch: &str, x: &Extra) -> Map<String, Value> {
    let momento = json!(escrever_iso(agora()));
    let v = json!({
        "slug": slug,
        "tarefa_id": x.tarefa_id,
        "pedido": fatiar(&mascarar(pedido), 400),
        "session_id": x.session_id,
        "subagente": {"tipo": x.especialista, "id": x.subagente_id, "modelo": x.modelo},
        "fase_prevc": x.fase,
        "branch": branch,
        "base_sha": x.base_sha,
        "head_sha": null,
        "merge_sha": null,
        "passo_concluido": null,
        "proximo_passo": PASSOS[0],
        "tentativas_ci": 0,
        "runs": {"ci_branch": null, "ci_dev": null, "deploy_dev": null},
        "beta_tag": null,
        "deploy_implantou": null,
        "review": {"sha": null, "achados_abertos": null},
        "pendencias": [],
        "situacao": "em_andamento",
        "criado_em": momento,
        "atualizado_em": momento,
    });
    v.as_object().cloned().unwrap_or_default()
}

fn iniciar(
    c: &Caminhos,
    slug: &str,
    pedido: &str,
    branch: &str,
    x: &Extra,
) -> Result<(Value, bool), String> {
    let dir = &c.execucao;
    if let Some(existente) = ler(dir, slug) {
        return Ok((existente, false));
    }
    if let Some(tid) = &x.tarefa_id {
        if !valido(tid) {
            return Err(format!(
                "tarefa inválida: {} (formato T-AAAAMMDD-NNNN)",
                repr(tid)
            ));
        }
    }
    let mut estado = novo_estado(slug, pedido, branch, x);
    // A pasta é criada ao gravar, depois de validar o slug.
    arquivo(dir, slug)?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    gravar(dir, &mut estado)?;
    registrar_log(
        dir,
        "iniciar",
        slug,
        &[
            ("branch", json!(branch)),
            (
                "pedido",
                estado.get("pedido").cloned().unwrap_or(Value::Null),
            ),
            ("tarefa_id", json!(x.tarefa_id)),
        ],
    );
    if let Some(tid) = &x.tarefa_id {
        let _ = tarefas::definir_execucao(&c.tarefas, tid, slug);
    }
    Ok((Value::Object(estado), true))
}

/// Situação da execução → estado da tarefa sintética da migração.
fn estado_migrado(situacao: &Value) -> &'static str {
    match situacao.as_str() {
        Some("em_andamento") => "em_andamento",
        Some("bloqueado" | "aguardando_dono") => "aguardando_dono",
        _ => "aberta",
    }
}

fn migrar_tarefas(c: &Caminhos) -> Result<Vec<(String, String)>, String> {
    let dir = &c.execucao;
    let mut migradas = Vec::new();
    for estado in pendentes(dir) {
        let Some(Value::Object(mut estado)) = Some(estado) else {
            continue;
        };
        let slug = match estado.get("slug") {
            Some(v) if verdadeiro(v) => t(v),
            _ => continue,
        };
        if verdadeiro(estado.get("tarefa_id").unwrap_or(&Value::Null)) || !slug_valido(&slug) {
            continue;
        }
        let tid = format!("T-migr-{slug}");
        if tarefas::ler(&c.tarefas, &tid).is_none() {
            let sub = estado.get("subagente").cloned().unwrap_or(Value::Null);
            let pedido = match estado.get("pedido") {
                Some(v) if verdadeiro(v) => t(v),
                _ => slug.clone(),
            };
            let sessao = estado
                .get("session_id")
                .and_then(Value::as_str)
                .map(str::to_string);
            tarefas::criar(
                &c.tarefas,
                &pedido,
                sessao.as_deref(),
                &json!({"especialista": campo(&sub, "tipo"), "modelo": campo(&sub, "modelo")}),
                tarefas::OpcoesCriar {
                    repositorio: None,
                    tarefa_id: Some(&tid),
                    estado: Some(estado_migrado(
                        estado.get("situacao").unwrap_or(&Value::Null),
                    )),
                    execucao_slug: Some(&slug),
                },
            )
            .map_err(|e| e.to_string())?;
        }
        estado.insert("tarefa_id".into(), json!(tid));
        gravar(dir, &mut estado)?;
        registrar_log(dir, "tarefa_migrada", &slug, &[("tarefa_id", json!(tid))]);
        migradas.push((slug, tid));
    }
    Ok(migradas)
}

/// Campos do subcomando `passo`.
#[derive(Default)]
struct CamposPasso {
    head_sha: Option<String>,
    merge_sha: Option<String>,
    base_sha: Option<String>,
    beta_tag: Option<String>,
    fase_prevc: Option<String>,
    run_ci_branch: Option<i64>,
    run_ci_dev: Option<i64>,
    run_deploy_dev: Option<i64>,
    review_sha: Option<String>,
    achados_abertos: i64,
    pendencias: Vec<String>,
    limpar_pendencias: bool,
    tentativa_ci: bool,
    situacao: Option<String>,
}

fn aplicar_passo(
    estado: &mut Map<String, Value>,
    passo: &str,
    x: &CamposPasso,
) -> Result<(), String> {
    let novo = indice_passo(passo).ok_or_else(|| {
        format!(
            "passo desconhecido: {passo} (válidos: {})",
            PASSOS.join(", ")
        )
    })?;
    let atual = estado
        .get("passo_concluido")
        .cloned()
        .unwrap_or(Value::Null);
    let avanca = match atual.as_str() {
        None if atual.is_null() => true,
        Some(a) => indice_passo(a).is_some_and(|i| novo >= i),
        None => false,
    };
    if !avanca && !atual.is_null() && atual.as_str().and_then(indice_passo).is_none() {
        // Passo antigo desconhecido: erro, em vez de adivinhar a ordem.
        return Err(format!("'{}' is not in list", t(&atual)));
    }
    if avanca {
        estado.insert("passo_concluido".into(), json!(passo));
        estado.insert("proximo_passo".into(), json!(proximo(Some(passo))));
    }
    for (chave, valor) in [
        ("head_sha", &x.head_sha),
        ("merge_sha", &x.merge_sha),
        ("base_sha", &x.base_sha),
        ("beta_tag", &x.beta_tag),
        ("fase_prevc", &x.fase_prevc),
    ] {
        if let Some(v) = valor.as_ref().filter(|v| !v.is_empty()) {
            estado.insert(chave.into(), json!(v));
        }
    }
    for (chave, valor) in [
        ("ci_branch", x.run_ci_branch),
        ("ci_dev", x.run_ci_dev),
        ("deploy_dev", x.run_deploy_dev),
    ] {
        if let Some(v) = valor.filter(|v| *v != 0) {
            roteador_nucleo::json::objeto_mut(estado, "runs").insert(chave.into(), json!(v));
        }
    }
    if let Some(sha) = x.review_sha.as_ref().filter(|v| !v.is_empty()) {
        estado.insert(
            "review".into(),
            json!({"sha": sha, "achados_abertos": x.achados_abertos}),
        );
    }
    if x.limpar_pendencias {
        estado.insert("pendencias".into(), json!([]));
    }
    for texto in &x.pendencias {
        roteador_nucleo::json::lista_mut(estado, "pendencias")
            .push(json!(fatiar(&mascarar(texto), 300)));
    }
    if x.tentativa_ci {
        let n = match estado.get("tentativas_ci") {
            Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
            _ => 0,
        } + 1;
        estado.insert("tentativas_ci".into(), json!(n));
        if n > MAX_TENTATIVAS_CI {
            estado.insert("situacao".into(), json!("bloqueado"));
        }
    }
    if let Some(s) = x.situacao.as_ref().filter(|s| !s.is_empty()) {
        if !SITUACOES.contains(&s.as_str()) {
            return Err(format!("situação desconhecida: {s}"));
        }
        estado.insert("situacao".into(), json!(s));
    } else if passo == "relatorio"
        && estado.get("passo_concluido").and_then(Value::as_str) == Some("relatorio")
        && estado.get("situacao").and_then(Value::as_str) == Some("em_andamento")
    {
        estado.insert("situacao".into(), json!("aguardando_dono"));
    }
    Ok(())
}

// ------------------------------------------------------------- verificação
/// Saída de um comando git (sem travas opcionais, para não atrapalhar quem está usando o
/// repositório); `None` em erro, fora de um repositório ou depois de `timeout_s`.
pub(crate) fn git(pasta: &Path, args: &[&str], timeout_s: u64) -> Option<String> {
    let mut comando = vec!["git", "--no-optional-locks"];
    comando.extend(args);
    let (codigo, saida) = rodar(&comando, pasta, timeout_s);
    (codigo == 0).then(|| saida.trim_end().to_string())
}

/// Roda um comando com prazo: (código, stdout sem espaços nas pontas). 127 se não iniciou.
fn rodar(comando: &[&str], cwd: &Path, timeout_s: u64) -> (i32, String) {
    let Some((programa, args)) = comando.split_first() else {
        return (127, String::new());
    };
    let filho = Command::new(programa)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let mut filho = match filho {
        Ok(f) => f,
        Err(e) => return (127, crate::armazem::nome_do_erro(&e).to_string()),
    };
    let mut saida = filho.stdout.take();
    let leitor = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(s) = saida.as_mut() {
            let _ = s.read_to_end(&mut bytes);
        }
        bytes
    });
    let limite = Instant::now() + Duration::from_secs(timeout_s);
    let codigo = loop {
        match filho.try_wait() {
            Ok(Some(s)) => break s.code().unwrap_or(1),
            Ok(None) if Instant::now() < limite => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = filho.kill();
                let _ = filho.wait();
                return (127, "tempo_esgotado".into());
            }
        }
    };
    let bytes = leitor.join().unwrap_or_default();
    (codigo, strip(&String::from_utf8_lossy(&bytes)).to_string())
}

fn ancestral(cwd: &Path, antigo: &str, novo: &str) -> bool {
    rodar(
        &["git", "merge-base", "--is-ancestor", antigo, novo],
        cwd,
        60,
    )
    .0 == 0
}

fn runs(cwd: &Path, workflow: &str, branch: &str) -> Vec<Value> {
    let (codigo, saida) = rodar(
        &[
            "gh",
            "run",
            "list",
            "--workflow",
            workflow,
            "--limit",
            "30",
            "--json",
            "databaseId,headSha,status,conclusion",
            "--branch",
            branch,
        ],
        cwd,
        60,
    );
    if codigo != 0 {
        return Vec::new();
    }
    let texto = if saida.is_empty() { "[]" } else { &saida };
    match serde_json::from_str::<Value>(texto) {
        Ok(Value::Array(l)) => l,
        _ => Vec::new(),
    }
}

/// Run verde cujo commit é `sha` ou descendente dele (o mais antigo dos descendentes).
fn run_verde_que_contem(cwd: &Path, lista: &[Value], sha: &str) -> Option<Value> {
    let verdes: Vec<&Value> = lista
        .iter()
        .filter(|r| {
            campo(r, "status").as_str() == Some("completed")
                && campo(r, "conclusion").as_str() == Some("success")
        })
        .collect();
    if let Some(exato) = verdes
        .iter()
        .find(|r| campo(r, "headSha").as_str() == Some(sha))
    {
        return Some((*exato).clone());
    }
    verdes
        .iter()
        .rev()
        .find(|r| ancestral(cwd, sha, campo(r, "headSha").as_str().unwrap_or("")))
        .map(|r| (*r).clone())
}

fn deploy_implantou(cwd: &Path, run_id: &Value, nome_job: &str) -> Value {
    if !verdadeiro(run_id) || nome_job.is_empty() {
        return Value::Null;
    }
    let id = t(run_id);
    let (codigo, saida) = rodar(&["gh", "run", "view", &id, "--json", "jobs"], cwd, 60);
    if codigo != 0 {
        return Value::Null;
    }
    let texto = if saida.is_empty() { "{}" } else { &saida };
    let Ok(dados) = serde_json::from_str::<Value>(texto) else {
        return Value::Null;
    };
    for job in campo(&dados, "jobs").as_array().into_iter().flatten() {
        if t(campo(job, "name")).starts_with(nome_job) {
            return json!(campo(job, "conclusion").as_str() == Some("success"));
        }
    }
    Value::Null
}

fn numeros(tag: &str) -> Vec<u64> {
    let mut saida = Vec::new();
    let mut atual = String::new();
    for c in tag.chars().chain(std::iter::once(' ')) {
        if c.is_ascii_digit() {
            atual.push(c);
        } else if !atual.is_empty() {
            saida.push(atual.parse().unwrap_or(0));
            atual.clear();
        }
    }
    saida
}

/// Nomes do pipeline do projeto (`extensoes.execucao.pipeline` da configuração). Workflow, job ou
/// tag vazios ou nulos desligam a etapa; sem a chave `pipeline`, valem os nomes de antes dela.
struct Pipeline {
    branch: String,
    ci: String,
    deploy: String,
    job_deploy: String,
    tag: String,
}

impl Pipeline {
    fn do_projeto(c: &Caminhos) -> Self {
        let config = crate::roteador::carregar_config(c).unwrap_or(Value::Null);
        Self::da_config(campo(
            campo(campo(&config, "extensoes"), "execucao"),
            "pipeline",
        ))
    }

    fn da_config(p: &Value) -> Self {
        let texto = |chave: &str, ausente: &str, antigo: &str| match p {
            Value::Object(m) => match m.get(chave) {
                None => ausente.to_string(),
                Some(v) => v.as_str().unwrap_or("").trim().to_string(),
            },
            _ => antigo.to_string(),
        };
        let branch = texto("branch_integracao", "dev", "dev");
        Self {
            branch: if branch.is_empty() {
                "dev".into()
            } else {
                branch
            },
            ci: texto("workflow_ci", "ci.yml", "ci.yml"),
            deploy: texto("workflow_deploy", "", "deploy-dev.yml"),
            job_deploy: texto("job_deploy", "", "Deploy DEV"),
            tag: texto("padrao_tag", "", "v*-beta.*"),
        }
    }
}

fn verificar(c: &Caminhos, slug: &str) -> Result<(Value, Vec<String>), String> {
    let dir = &c.execucao;
    let Some(Value::Object(mut estado)) = ler(dir, slug) else {
        return Err(format!("sem estado para `{slug}` em {}", dir.display()));
    };
    let (codigo, saida) = rodar(&["git", "rev-parse", "--show-toplevel"], &c.raiz, 60);
    let cwd = if codigo == 0 && !saida.is_empty() {
        PathBuf::from(saida)
    } else {
        c.raiz.clone()
    };
    let pipe = Pipeline::do_projeto(c);
    let integracao = format!("origin/{}", pipe.branch);
    let mut obs = Vec::new();
    rodar(
        &["git", "fetch", "--quiet", "--prune", "--tags", "origin"],
        &cwd,
        120,
    );
    let mut provado: Option<&str> = None;
    let branch = estado
        .get("branch")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut remoto: Option<String> = None;
    if !branch.is_empty() {
        let (codigo, saida) = rodar(
            // Nome completo: só `login` casaria também com `feature/login`.
            &[
                "git",
                "ls-remote",
                "origin",
                &format!("refs/heads/{branch}"),
            ],
            &cwd,
            60,
        );
        if codigo == 0 && !saida.is_empty() {
            let r = saida.split_whitespace().next().unwrap_or("").to_string();
            obs.push(format!("branch remota `{branch}` em {}", fatiar(&r, 8)));
            remoto = Some(r);
            provado = Some("branch_criada");
        } else {
            obs.push(format!(
                "branch remota `{branch}` não existe (pode já ter sido apagada após o merge)"
            ));
        }
    }
    let head = estado
        .get("head_sha")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if !head.is_empty() {
        if let Some(r) = &remoto {
            if r == &head || ancestral(&cwd, &head, r) {
                provado = Some("push");
            }
        }
        if pipe.ci.is_empty() {
            if provado == Some("push") {
                provado = Some("ci_branch");
                obs.push("projeto sem workflow de CI: etapa dispensada".into());
            }
        } else if let Some(run) = run_verde_que_contem(&cwd, &runs(&cwd, &pipe.ci, &branch), &head)
        {
            roteador_nucleo::json::objeto_mut(&mut estado, "runs")
                .insert("ci_branch".into(), campo(&run, "databaseId").clone());
            provado = Some("ci_branch");
        }
        if ancestral(&cwd, &head, &integracao) {
            let negado = format!("^{head}");
            let (codigo, saida) = rodar(
                &[
                    "git",
                    "log",
                    &integracao,
                    "--merges",
                    "--ancestry-path",
                    "--reverse",
                    "--format=%H",
                    &negado,
                ],
                &cwd,
                60,
            );
            let merge = (codigo == 0 && !saida.is_empty())
                .then(|| splitlines(&saida).first().map(|s| s.to_string()))
                .flatten();
            if let Some(m) = merge {
                if !verdadeiro(estado.get("merge_sha").unwrap_or(&Value::Null)) {
                    estado.insert("merge_sha".into(), json!(m));
                }
            }
            provado = Some("merge");
            obs.push(format!("head {} já está na {integracao}", fatiar(&head, 8)));
        }
    }
    let merge_sha = estado
        .get("merge_sha")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if !merge_sha.is_empty() && ancestral(&cwd, &merge_sha, &integracao) {
        if indice_passo(provado.unwrap_or("planejado")) < indice_passo("merge") {
            provado = Some("merge");
        }
        let ci = if pipe.ci.is_empty() {
            Some(Value::Null)
        } else {
            run_verde_que_contem(&cwd, &runs(&cwd, &pipe.ci, &pipe.branch), &merge_sha)
        };
        if let Some(run) = ci {
            if verdadeiro(&run) {
                roteador_nucleo::json::objeto_mut(&mut estado, "runs")
                    .insert("ci_dev".into(), campo(&run, "databaseId").clone());
            }
            provado = Some("ci_dev");
            if pipe.deploy.is_empty() {
                provado = Some("deploy_dev");
                obs.push("projeto sem workflow de deploy: etapa dispensada".into());
            } else if let Some(dep) =
                run_verde_que_contem(&cwd, &runs(&cwd, &pipe.deploy, &pipe.branch), &merge_sha)
            {
                roteador_nucleo::json::objeto_mut(&mut estado, "runs")
                    .insert("deploy_dev".into(), campo(&dep, "databaseId").clone());
                provado = Some("deploy_dev");
                let implantou = deploy_implantou(&cwd, campo(&dep, "databaseId"), &pipe.job_deploy);
                if implantou == json!(false) {
                    obs.push(
                        "Deploy → DEV verde sem implantar (job de deploy pulado: só ferramental/docs \
                         mudou); sem beta nova, nada a levar para prod"
                            .into(),
                    );
                }
                estado.insert("deploy_implantou".into(), implantou);
            }
        }
        let (codigo, saida) = if pipe.tag.is_empty() {
            (0, String::new())
        } else {
            rodar(
                &["git", "tag", "--contains", &merge_sha, "--list", &pipe.tag],
                &cwd,
                60,
            )
        };
        if codigo == 0 && !saida.is_empty() {
            let mut tags: Vec<&str> = saida.split_whitespace().collect();
            tags.sort_by_key(|t| numeros(t));
            if let Some(primeira) = tags.first() {
                estado.insert("beta_tag".into(), json!(primeira));
                obs.push(format!("beta que contém o merge: {primeira}"));
            }
        }
    }
    let atual = estado
        .get("passo_concluido")
        .and_then(Value::as_str)
        .map(str::to_string);
    let i_provado = provado.and_then(indice_passo);
    let i_atual = atual.as_deref().and_then(indice_passo);
    if let (Some(p), Some(ip)) = (provado, i_provado) {
        if atual.is_none() || i_atual.is_some_and(|ia| ip > ia) {
            obs.push(format!(
                "estado atrasado: `{}` → `{p}` (comprovado no git/GitHub)",
                atual.as_deref().unwrap_or("nenhum")
            ));
            estado.insert("passo_concluido".into(), json!(p));
            estado.insert("proximo_passo".into(), json!(proximo(Some(p))));
        } else if let (Some(a), Some(ia)) = (atual.as_deref(), i_atual) {
            if ip < ia
                && matches!(a, "merge" | "ci_dev" | "deploy_dev")
                && indice_passo("merge").is_some_and(|im| ip < im)
            {
                obs.push(format!(
                    "DIVERGÊNCIA: estado diz `{a}`, mas o merge não aparece na {integracao}"
                ));
            }
        }
    }
    let concluido = estado
        .get("passo_concluido")
        .and_then(Value::as_str)
        .map(str::to_string);
    estado.insert("proximo_passo".into(), json!(proximo(concluido.as_deref())));
    gravar(dir, &mut estado)?;
    registrar_log(
        dir,
        "verificar",
        slug,
        &[
            (
                "passo",
                estado
                    .get("passo_concluido")
                    .cloned()
                    .unwrap_or(Value::Null),
            ),
            ("observacoes", json!(obs.len())),
        ],
    );
    Ok((Value::Object(estado), obs))
}

// ------------------------------------------------------------------ CLI
fn imprimir(dados: &Value) {
    println!("{}", texto_json(dados, 2));
}

/// Argumentos: posicionais e `--opção valor`/`--opção=valor`.
struct Args {
    posicionais: Vec<String>,
    opcoes: Vec<(String, Option<String>)>,
}

fn separar(argv: &[String], com_valor: &[&str], sem_valor: &[&str]) -> Result<Args, String> {
    let mut posicionais = Vec::new();
    let mut opcoes = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let a = &argv[i];
        if let Some(nome) = a.strip_prefix("--") {
            let (nome, valor) = match nome.split_once('=') {
                Some((n, v)) => (n.to_string(), Some(v.to_string())),
                None => (nome.to_string(), None),
            };
            if sem_valor.contains(&nome.as_str()) {
                opcoes.push((nome, None));
            } else if com_valor.contains(&nome.as_str()) {
                let valor = match valor {
                    Some(v) => v,
                    None => {
                        i += 1;
                        argv.get(i)
                            .cloned()
                            .ok_or_else(|| format!("argument --{nome}: expected one argument"))?
                    }
                };
                opcoes.push((nome, Some(valor)));
            } else {
                return Err(format!("unrecognized arguments: {a}"));
            }
        } else {
            posicionais.push(a.clone());
        }
        i += 1;
    }
    Ok(Args {
        posicionais,
        opcoes,
    })
}

impl Args {
    fn valor(&self, nome: &str) -> Option<String> {
        self.opcoes
            .iter()
            .rev()
            .find(|(n, _)| n == nome)
            .and_then(|(_, v)| v.clone())
    }

    fn todos(&self, nome: &str) -> Vec<String> {
        self.opcoes
            .iter()
            .filter(|(n, _)| n == nome)
            .filter_map(|(_, v)| v.clone())
            .collect()
    }

    fn tem(&self, nome: &str) -> bool {
        self.opcoes.iter().any(|(n, _)| n == nome)
    }

    fn inteiro(&self, nome: &str) -> Result<Option<i64>, String> {
        match self.valor(nome) {
            None => Ok(None),
            Some(v) => strip(&v)
                .parse()
                .map(Some)
                .map_err(|_| format!("argument --{nome}: invalid int value: '{v}'")),
        }
    }
}

const USO: &str = "usage: roteador execucao [-h] {iniciar,passo,status,pendentes,verificar,grupo,retomada,migrar-tarefas} ...";

fn erro_uso(texto: &str) -> i32 {
    eprintln!("{USO}\nroteador execucao: error: {texto}");
    2
}

/// `roteador execucao <subcomando> ...`: saída e arquivos de estado da execução.
pub fn main(c: &Caminhos, argv: &[String]) -> i32 {
    let Some((comando, resto)) = argv.split_first() else {
        return erro_uso("the following arguments are required: comando");
    };
    let resultado = match comando.as_str() {
        "iniciar" => cmd_iniciar(c, resto),
        "passo" => cmd_passo(c, resto),
        "status" => cmd_simples(resto, 1).map(|p| {
            let dir = &c.execucao;
            match p.first() {
                Some(slug) => imprimir(&ler(dir, slug).unwrap_or(Value::Null)),
                None => imprimir(&Value::Array(listar(dir))),
            }
            0
        }),
        "pendentes" => cmd_simples(resto, 0).map(|_| {
            let texto = resumo_pendentes(c, None);
            println!("{}", if texto.is_empty() { "nenhuma execução pendente" } else { &texto });
            0
        }),
        "migrar-tarefas" => cmd_simples(resto, 0).and_then(|_| {
            let migradas = migrar_tarefas(c).map_err(Erro::Valor)?;
            let linhas: Vec<String> = migradas.iter().map(|(s, t)| format!("{s} → {t}")).collect();
            println!("{}", if linhas.is_empty() { "nada a migrar".into() } else { linhas.join("\n") });
            Ok(0)
        }),
        "verificar" => cmd_verificar(c, resto),
        "grupo" | "retomada" => cmd_grupo_retomada(c, comando, resto),
        outro => return erro_uso(&format!(
            "argument comando: invalid choice: '{outro}' (choose from iniciar, passo, status, pendentes, verificar, grupo, retomada, migrar-tarefas)"
        )),
    };
    match resultado {
        Ok(codigo) => codigo,
        Err(Erro::Uso(texto)) => erro_uso(&texto),
        Err(Erro::Valor(texto)) => {
            eprintln!("erro: {texto}");
            1
        }
    }
}

enum Erro {
    Uso(String),
    Valor(String),
}

fn cmd_simples(resto: &[String], max_posicionais: usize) -> Result<Vec<String>, Erro> {
    let a = separar(resto, &[], &[]).map_err(Erro::Uso)?;
    if a.posicionais.len() > max_posicionais {
        return Err(Erro::Uso(format!(
            "unrecognized arguments: {}",
            a.posicionais[max_posicionais..].join(" ")
        )));
    }
    Ok(a.posicionais)
}

fn posicional(a: &Args, n: usize, nomes: &[&str]) -> Result<(), Erro> {
    if a.posicionais.len() < n {
        return Err(Erro::Uso(format!(
            "the following arguments are required: {}",
            nomes[a.posicionais.len()..].join(", ")
        )));
    }
    if a.posicionais.len() > n {
        return Err(Erro::Uso(format!(
            "unrecognized arguments: {}",
            a.posicionais[n..].join(" ")
        )));
    }
    Ok(())
}

fn cmd_iniciar(c: &Caminhos, resto: &[String]) -> Result<i32, Erro> {
    let a = separar(
        resto,
        &[
            "pedido",
            "branch",
            "fase",
            "especialista",
            "modelo",
            "subagente-id",
            "session-id",
            "base-sha",
            "tarefa",
        ],
        &[],
    )
    .map_err(Erro::Uso)?;
    posicional(&a, 1, &["slug"])?;
    let branch = a
        .valor("branch")
        .ok_or_else(|| Erro::Uso("the following arguments are required: --branch".into()))?;
    let extra = Extra {
        tarefa_id: a.valor("tarefa"),
        session_id: a.valor("session-id"),
        especialista: a.valor("especialista"),
        subagente_id: a.valor("subagente-id"),
        modelo: a.valor("modelo"),
        fase: a.valor("fase"),
        base_sha: a.valor("base-sha"),
    };
    let pedido = a.valor("pedido").unwrap_or_default();
    let (estado, criado) =
        iniciar(c, &a.posicionais[0], &pedido, &branch, &extra).map_err(Erro::Valor)?;
    println!(
        "{}",
        if criado {
            "criado"
        } else {
            "já existia (nada alterado)"
        }
    );
    imprimir(&estado);
    Ok(0)
}

fn cmd_passo(c: &Caminhos, resto: &[String]) -> Result<i32, Erro> {
    let a = separar(
        resto,
        &[
            "sha",
            "merge-sha",
            "base-sha",
            "beta-tag",
            "fase",
            "run-ci-branch",
            "run-ci-dev",
            "run-deploy-dev",
            "review-sha",
            "achados-abertos",
            "pendencia",
            "situacao",
        ],
        &["limpar-pendencias", "tentativa-ci"],
    )
    .map_err(Erro::Uso)?;
    posicional(&a, 2, &["slug", "passo"])?;
    let (slug, passo) = (&a.posicionais[0], &a.posicionais[1]);
    if !PASSOS.contains(&passo.as_str()) {
        return Err(Erro::Uso(format!(
            "argument passo: invalid choice: '{passo}' (choose from {})",
            PASSOS.join(", ")
        )));
    }
    if let Some(s) = a.valor("situacao") {
        if !SITUACOES.contains(&s.as_str()) {
            return Err(Erro::Uso(format!(
                "argument --situacao: invalid choice: '{s}' (choose from {})",
                SITUACOES.join(", ")
            )));
        }
    }
    let campos = CamposPasso {
        head_sha: a.valor("sha"),
        merge_sha: a.valor("merge-sha"),
        base_sha: a.valor("base-sha"),
        beta_tag: a.valor("beta-tag"),
        fase_prevc: a.valor("fase"),
        run_ci_branch: a.inteiro("run-ci-branch").map_err(Erro::Uso)?,
        run_ci_dev: a.inteiro("run-ci-dev").map_err(Erro::Uso)?,
        run_deploy_dev: a.inteiro("run-deploy-dev").map_err(Erro::Uso)?,
        review_sha: a.valor("review-sha"),
        achados_abertos: a
            .inteiro("achados-abertos")
            .map_err(Erro::Uso)?
            .unwrap_or(0),
        pendencias: a.todos("pendencia"),
        limpar_pendencias: a.tem("limpar-pendencias"),
        tentativa_ci: a.tem("tentativa-ci"),
        situacao: a.valor("situacao"),
    };
    let dir = &c.execucao;
    let Some(Value::Object(mut estado)) = ler(dir, slug) else {
        eprintln!("sem estado para `{slug}`; rode `iniciar` antes");
        return Ok(1);
    };
    aplicar_passo(&mut estado, passo, &campos).map_err(Erro::Valor)?;
    gravar(dir, &mut estado).map_err(Erro::Valor)?;
    registrar_log(
        dir,
        "passo",
        slug,
        &[
            ("passo", json!(passo)),
            (
                "situacao",
                estado.get("situacao").cloned().unwrap_or(Value::Null),
            ),
            (
                "tentativas_ci",
                estado.get("tentativas_ci").cloned().unwrap_or(Value::Null),
            ),
        ],
    );
    let estado = Value::Object(estado);
    imprimir(&estado);
    if campo(&estado, "situacao").as_str() == Some("bloqueado") {
        eprintln!(
            "BLOQUEADO: {} tentativas de CI (máximo {MAX_TENTATIVAS_CI}); pare e relate ao dono com o log \
             resumido e mascarado.",
            t(campo(&estado, "tentativas_ci"))
        );
    }
    Ok(0)
}

fn cmd_grupo_retomada(c: &Caminhos, comando: &str, resto: &[String]) -> Result<i32, Erro> {
    let grupo = comando == "grupo";
    let a = separar(
        resto,
        if grupo {
            &["especialista", "modelo"]
        } else {
            &["especialista", "modelo", "subagente-id", "sessao"]
        },
        &[],
    )
    .map_err(Erro::Uso)?;
    if grupo {
        posicional(&a, 2, &["slug", "grupo"])?;
    } else {
        posicional(&a, 1, &["slug"])?;
    }
    let slug = &a.posicionais[0];
    let dir = &c.execucao;
    let Some(Value::Object(mut estado)) = ler(dir, slug) else {
        eprintln!("sem estado para `{slug}`; rode `iniciar` antes");
        return Ok(1);
    };
    if grupo {
        let nome = &a.posicionais[1];
        if !slug_valido(nome) {
            return Err(Erro::Valor(format!(
                "grupo inválido: {} (use kebab-case minúsculo)",
                repr(nome)
            )));
        }
        estado.insert(
            "grupo".into(),
            json!({"slug": nome, "especialista": a.valor("especialista"), "modelo": a.valor("modelo")}),
        );
        gravar(dir, &mut estado).map_err(Erro::Valor)?;
        registrar_log(dir, "grupo", slug, &[("grupo", json!(nome))]);
    } else {
        let (especialista, modelo, sub_id, sessao) = (
            a.valor("especialista"),
            a.valor("modelo"),
            a.valor("subagente-id"),
            a.valor("sessao"),
        );
        estado.insert(
            "retomada".into(),
            json!({"em": escrever_iso(agora()), "especialista": especialista, "modelo": modelo,
                   "subagente_id": sub_id, "sessao": sessao}),
        );
        let sub = roteador_nucleo::json::objeto_mut(&mut estado, "subagente");
        for (chave, valor) in [
            ("tipo", &especialista),
            ("modelo", &modelo),
            ("id", &sub_id),
        ] {
            if let Some(v) = valor.as_ref().filter(|v| !v.is_empty()) {
                sub.insert(chave.into(), json!(v));
            }
        }
        gravar(dir, &mut estado).map_err(Erro::Valor)?;
        registrar_log(
            dir,
            "retomada_enviada",
            slug,
            &[
                ("especialista", json!(especialista.unwrap_or_default())),
                ("sessao", json!(sessao.unwrap_or_default())),
                (
                    "passo",
                    estado
                        .get("passo_concluido")
                        .cloned()
                        .unwrap_or(Value::Null),
                ),
            ],
        );
    }
    imprimir(&Value::Object(estado));
    Ok(0)
}

fn cmd_verificar(c: &Caminhos, resto: &[String]) -> Result<i32, Erro> {
    let a = separar(resto, &[], &[]).map_err(Erro::Uso)?;
    posicional(&a, 1, &["slug"])?;
    let (estado, obs) = verificar(c, &a.posicionais[0]).map_err(Erro::Valor)?;
    for linha in obs {
        println!("- {linha}");
    }
    println!(
        "passo concluído: {} · próximo: {} · situação: {}",
        t(campo(&estado, "passo_concluido")),
        t(campo(&estado, "proximo_passo")),
        t(campo(&estado, "situacao"))
    );
    Ok(0)
}
