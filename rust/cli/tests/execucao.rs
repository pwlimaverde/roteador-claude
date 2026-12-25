//! Estado da execução ponta a ponta pela linha de comando, como o agente usa: de outra pasta,
//! sem `CLAUDE_PROJECT_DIR` e com o comando exatamente como o gancho o injeta.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use roteador_ferramentas::corpus::Temporario;
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_roteador");

struct Projeto {
    temp: Temporario,
}

impl Projeto {
    fn novo() -> Self {
        let p = Self {
            temp: Temporario::novo("roteador execucao-").unwrap(),
        };
        fs::create_dir_all(p.raiz()).unwrap();
        fs::create_dir_all(p.fora()).unwrap();
        p
    }
    fn raiz(&self) -> PathBuf {
        self.temp.0.canonicalize().unwrap().join("projeto")
    }
    fn fora(&self) -> PathBuf {
        self.temp.0.join("worktree")
    }
    fn comando(&self, programa: &str) -> Command {
        let mut cmd = Command::new(programa);
        cmd.env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.temp.0.join("home"))
            .env("LANG", "C.UTF-8")
            .current_dir(self.fora());
        cmd
    }
    fn execucao(&self, args: &[&str]) -> (i32, String) {
        let saida = self
            .comando(BIN)
            .args(["execucao", "--projeto"])
            .arg(self.raiz())
            .args(args)
            .output()
            .unwrap();
        resultado(&saida)
    }
    fn estado(&self, slug: &str) -> Value {
        let arquivo = self
            .raiz()
            .join(format!(".claude/roteador/execucao/{slug}.json"));
        serde_json::from_str(&fs::read_to_string(arquivo).unwrap()).unwrap()
    }
}

fn resultado(saida: &Output) -> (i32, String) {
    (
        saida.status.code().unwrap_or(-1),
        format!(
            "{}{}",
            String::from_utf8_lossy(&saida.stdout),
            String::from_utf8_lossy(&saida.stderr)
        ),
    )
}

#[test]
fn estado_vai_para_o_projeto_mesmo_rodando_de_outra_pasta() {
    let p = Projeto::novo();
    let (codigo, saida) = p.execucao(&["iniciar", "minha-tarefa", "--branch", "feature/x"]);
    assert_eq!(codigo, 0, "{saida}");
    assert_eq!(p.estado("minha-tarefa")["branch"], json!("feature/x"));
    assert!(!p.fora().join(".claude").exists());
    // Repetir não recria nem apaga o que já foi feito.
    let (codigo, saida) = p.execucao(&["iniciar", "minha-tarefa", "--branch", "outra"]);
    assert_eq!(codigo, 0);
    assert!(saida.contains("já existia"), "{saida}");
    assert_eq!(p.estado("minha-tarefa")["branch"], json!("feature/x"));
}

#[test]
fn passos_avancam_e_a_execucao_sai_das_pendentes_no_fim() {
    let p = Projeto::novo();
    p.execucao(&["iniciar", "t1", "--branch", "feature/x"]);
    let (codigo, saida) = p.execucao(&["passo", "t1", "push", "--sha", "abc"]);
    assert_eq!(codigo, 0, "{saida}");
    let estado = p.estado("t1");
    assert_eq!(estado["passo_concluido"], json!("push"));
    assert_eq!(estado["proximo_passo"], json!("ci_branch"));
    let (_, saida) = p.execucao(&["pendentes"]);
    assert!(saida.contains("`t1`"), "{saida}");
    p.execucao(&["passo", "t1", "relatorio", "--situacao", "concluido"]);
    let (_, saida) = p.execucao(&["pendentes"]);
    assert!(saida.contains("nenhuma execução pendente"), "{saida}");
}

#[test]
fn tentativa_de_ci_alem_do_maximo_bloqueia() {
    let p = Projeto::novo();
    p.execucao(&["iniciar", "t1", "--branch", "feature/x"]);
    for _ in 0..3 {
        p.execucao(&["passo", "t1", "push", "--tentativa-ci"]);
    }
    assert_eq!(p.estado("t1")["situacao"], json!("em_andamento"));
    p.execucao(&["passo", "t1", "push", "--tentativa-ci"]);
    assert_eq!(p.estado("t1")["situacao"], json!("bloqueado"));
}

#[test]
fn entradas_invalidas_nao_gravam() {
    let p = Projeto::novo();
    let (codigo, _) = p.execucao(&["iniciar", "../fuga", "--branch", "x"]);
    assert_eq!(codigo, 1);
    let (codigo, _) = p.execucao(&["passo", "t1", "passo-que-nao-existe"]);
    assert_eq!(codigo, 2);
    let (codigo, saida) = p.execucao(&["passo", "t1", "push"]);
    assert_eq!(codigo, 1);
    assert!(saida.contains("rode `iniciar` antes"), "{saida}");
    let saida = p
        .comando(BIN)
        .args(["execucao", "--projeto", "/nao/existe", "pendentes"])
        .output()
        .unwrap();
    assert_eq!(saida.status.code(), Some(1));
}

/// O texto que o gancho injeta precisa ser um comando que roda, copiado e colado num shell.
#[cfg(unix)]
#[test]
fn comando_injetado_pelo_gancho_roda_num_shell() {
    let p = Projeto::novo();
    let plugin = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let instalar = p
        .comando(BIN)
        .env("CLAUDE_PLUGIN_ROOT", &plugin)
        .args(["instalar", "--projeto"])
        .arg(p.raiz())
        .output()
        .unwrap();
    assert!(instalar.status.success());
    p.execucao(&["iniciar", "t1", "--branch", "feature/x"]);

    let mut filho = p
        .comando(BIN)
        .env("CLAUDE_PROJECT_DIR", p.raiz())
        .env("ROTEADOR_CONTINUIDADE_DIR", p.temp.0.join("cont"))
        .arg("hook")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let evento = json!({"hook_event_name": "SessionStart", "session_id": "s1",
                        "source": "startup", "cwd": p.raiz()});
    let mut entrada = filho.stdin.take().unwrap();
    entrada.write_all(evento.to_string().as_bytes()).unwrap();
    drop(entrada);
    let (_, saida) = resultado(&filho.wait_with_output().unwrap());
    let saida: Value = serde_json::from_str(&saida).unwrap();
    let texto = saida["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    let comando = texto
        .split('`')
        .find(|t| t.contains(" execucao --projeto ") && t.ends_with("verificar <slug>"))
        .unwrap_or_else(|| panic!("sem comando no texto: {texto}"))
        .replace("verificar <slug>", "status t1");
    let (codigo, saida) = resultado(&p.comando("sh").args(["-c", &comando]).output().unwrap());
    assert_eq!(codigo, 0, "{comando}: {saida}");
    assert!(saida.contains("feature/x"), "{comando}: {saida}");
}

/// Repositório com `origin` local e um `gh` falso no PATH, que responde pelo workflow pedido.
#[cfg(unix)]
struct Pipeline {
    p: Projeto,
}

#[cfg(unix)]
impl Pipeline {
    fn novo(pipeline: Option<Value>) -> Self {
        let p = Projeto::novo();
        let raiz = p.raiz();
        let s = Self { p };
        fs::create_dir_all(s.p.temp.0.join("bin")).unwrap();
        s.git(&["init", "-q", "--bare", "../origin.git"]);
        s.git(&["init", "-q", "-b", "integra"]);
        s.git(&["remote", "add", "origin", "../origin.git"]);
        s.git(&["commit", "-q", "--allow-empty", "-m", "base"]);
        s.git(&["push", "-q", "origin", "integra"]);
        if let Some(pipeline) = pipeline {
            let modelo =
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modelos/config.json");
            let mut config: Value =
                serde_json::from_str(&fs::read_to_string(modelo).unwrap()).unwrap();
            config["extensoes"]["execucao"] = json!({"ativa": true, "pipeline": pipeline});
            fs::create_dir_all(raiz.join(".claude/roteador")).unwrap();
            fs::write(
                raiz.join(".claude/roteador/config.json"),
                config.to_string(),
            )
            .unwrap();
        }
        s
    }
    fn git(&self, args: &[&str]) -> String {
        let saida = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .current_dir(self.p.raiz())
            .output()
            .unwrap();
        assert!(saida.status.success(), "git {args:?}: {saida:?}");
        String::from_utf8(saida.stdout).unwrap().trim().to_string()
    }
    /// Commit numa branch publicada; devolve o SHA.
    fn feature(&self, branch: &str) -> String {
        self.git(&["switch", "-q", "-c", branch, "integra"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", branch]);
        self.git(&["push", "-q", "origin", branch]);
        self.git(&["rev-parse", "HEAD"])
    }
    fn mesclar(&self, branch: &str) -> String {
        self.git(&["switch", "-q", "integra"]);
        self.git(&["merge", "-q", "--no-ff", "-m", "merge", branch]);
        self.git(&["push", "-q", "origin", "integra"]);
        self.git(&["rev-parse", "HEAD"])
    }
    /// `gh run list` devolve um run verde em `sha` para cada workflow listado, só nele.
    fn gh(&self, runs: &[(&str, &str)]) {
        use std::os::unix::fs::PermissionsExt;
        let casos: String = runs
            .iter()
            .map(|(workflow, sha)| {
                format!(
                    "*' --workflow {workflow} '*) echo '[{{\"databaseId\":7,\"headSha\":\"{sha}\",\"status\":\"completed\",\"conclusion\":\"success\"}}]';;\n"
                )
            })
            .collect();
        let arquivo = self.p.temp.0.join("bin/gh");
        fs::write(
            &arquivo,
            format!(
                "#!/bin/sh\ncase \" $* \" in\n*' run view '*) echo '{{\"jobs\":[{{\"name\":\"Publica site\",\"conclusion\":\"success\"}}]}}';;\n{casos}*) echo '[]';;\nesac\n"
            ),
        )
        .unwrap();
        fs::set_permissions(&arquivo, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fn verificar(&self, slug: &str) -> (Value, String) {
        let caminho = format!(
            "{}:{}",
            self.p.temp.0.join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let saida = self
            .p
            .comando(BIN)
            .env("PATH", caminho)
            .args(["execucao", "--projeto"])
            .arg(self.p.raiz())
            .args(["verificar", slug])
            .output()
            .unwrap();
        let (codigo, texto) = resultado(&saida);
        assert_eq!(codigo, 0, "{texto}");
        (self.p.estado(slug), texto)
    }
}

#[cfg(unix)]
#[test]
fn verificar_segue_o_pipeline_da_configuracao() {
    let s = Pipeline::novo(Some(json!({"branch_integracao": "integra",
        "workflow_ci": "testes.yml", "workflow_deploy": "publica.yml",
        "job_deploy": "Publica", "padrao_tag": "teste-*"})));
    let head = s.feature("feature/x");
    s.p.execucao(&["iniciar", "t1", "--branch", "feature/x"]);
    s.p.execucao(&["passo", "t1", "branch_criada", "--sha", &head]);
    s.gh(&[]);
    assert_eq!(s.verificar("t1").0["passo_concluido"], json!("push"));
    s.gh(&[("testes.yml", &head)]);
    assert_eq!(s.verificar("t1").0["passo_concluido"], json!("ci_branch"));

    let merge = s.mesclar("feature/x");
    s.git(&["tag", "teste-10"]);
    s.git(&["tag", "teste-9"]);
    s.git(&["push", "-q", "origin", "--tags"]);
    let (estado, _) = s.verificar("t1");
    assert_eq!(estado["passo_concluido"], json!("merge"));
    assert_eq!(estado["merge_sha"], json!(merge));
    assert_eq!(estado["beta_tag"], json!("teste-9"));
    s.gh(&[("testes.yml", &merge)]);
    assert_eq!(s.verificar("t1").0["passo_concluido"], json!("ci_dev"));
    s.gh(&[("testes.yml", &merge), ("publica.yml", &merge)]);
    let (estado, _) = s.verificar("t1");
    assert_eq!(estado["passo_concluido"], json!("deploy_dev"));
    assert_eq!(estado["deploy_implantou"], json!(true));
}

#[cfg(unix)]
#[test]
fn projeto_sem_deploy_termina_no_ci() {
    let s = Pipeline::novo(Some(
        json!({"branch_integracao": "integra", "workflow_deploy": null}),
    ));
    let head = s.feature("feature/x");
    s.p.execucao(&["iniciar", "t1", "--branch", "feature/x"]);
    s.p.execucao(&["passo", "t1", "push", "--sha", &head]);
    let merge = s.mesclar("feature/x");
    s.gh(&[("ci.yml", &merge)]);
    let (estado, saida) = s.verificar("t1");
    assert_eq!(estado["passo_concluido"], json!("deploy_dev"));
    assert!(saida.contains("sem workflow de deploy"), "{saida}");
}

/// `login` não pode ser confundida com `feature/login`.
#[cfg(unix)]
#[test]
fn branch_de_mesmo_sufixo_nao_conta_como_criada() {
    let s = Pipeline::novo(None);
    s.feature("feature/login");
    s.gh(&[]);
    s.p.execucao(&["iniciar", "t1", "--branch", "login"]);
    let (estado, saida) = s.verificar("t1");
    assert_eq!(estado["passo_concluido"], Value::Null);
    assert!(saida.contains("não existe"), "{saida}");
}

#[cfg(unix)]
#[test]
fn projeto_sem_ci_nem_deploy_termina_no_merge() {
    let s = Pipeline::novo(Some(json!({"branch_integracao": "integra",
        "workflow_ci": null, "workflow_deploy": null})));
    let head = s.feature("feature/x");
    s.p.execucao(&["iniciar", "t1", "--branch", "feature/x"]);
    s.p.execucao(&["passo", "t1", "branch_criada", "--sha", &head]);
    s.gh(&[]);
    assert_eq!(s.verificar("t1").0["passo_concluido"], json!("ci_branch"));
    s.mesclar("feature/x");
    assert_eq!(s.verificar("t1").0["passo_concluido"], json!("deploy_dev"));
}
