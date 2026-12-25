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
