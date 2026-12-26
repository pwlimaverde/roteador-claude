//! Projeto descartável e execução do motor, para os testes por evento.

#![allow(dead_code)]

use roteador_ferramentas::corpus::Temporario;
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub struct Projeto {
    temp: Temporario,
    extra: Vec<(String, String)>,
}

impl Projeto {
    /// Projeto com o modelo de configuração, no modo `on`, sem repositório git.
    pub fn novo() -> Self {
        let p = Projeto {
            temp: Temporario::novo("roteador-teste-").unwrap(),
            extra: Vec::new(),
        };
        p.config(|_| {});
        fs::write(p.estado().join("modo"), "on").unwrap();
        p
    }
    pub fn com_git() -> Self {
        let p = Self::novo();
        p.git(&["init", "-q", "-b", "main"]);
        fs::write(p.raiz().join(".gitignore"), ".claude/\n").unwrap();
        p.commit("inicio");
        p
    }
    pub fn variavel(mut self, nome: &str, valor: &str) -> Self {
        self.extra.push((nome.into(), valor.into()));
        self
    }
    pub fn base(&self) -> &Path {
        &self.temp.0
    }
    pub fn raiz(&self) -> PathBuf {
        self.temp.0.join("app")
    }
    pub fn estado(&self) -> PathBuf {
        self.raiz().join(".claude/roteador")
    }
    pub fn config(&self, mudar: impl FnOnce(&mut Value)) {
        let modelo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modelos/config.json");
        let mut c: Value = serde_json::from_str(&fs::read_to_string(modelo).unwrap()).unwrap();
        mudar(&mut c);
        fs::create_dir_all(self.estado()).unwrap();
        fs::write(self.estado().join("config.json"), c.to_string()).unwrap();
    }
    pub fn git(&self, args: &[&str]) -> String {
        let s = Command::new("git")
            .args(["-c", "user.name=teste", "-c", "user.email=teste@exemplo"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(self.raiz())
            .output()
            .unwrap();
        assert!(s.status.success(), "git {args:?}");
        String::from_utf8(s.stdout).unwrap().trim().to_string()
    }
    pub fn commit(&self, titulo: &str) {
        self.git(&["add", "."]);
        self.git(&["commit", "-q", "--allow-empty", "-m", titulo]);
    }
    /// (código, stdout, stderr).
    pub fn rodar(&self, args: &[&str], entrada: &str) -> (i32, String, String) {
        let mut filho = Command::new(env!("CARGO_BIN_EXE_roteador"))
            .args(args)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            // Sem ela, o Windows não abre conexões.
            .envs(std::env::var("SYSTEMROOT").map(|v| ("SYSTEMROOT", v)))
            .env("HOME", self.temp.0.join("home"))
            .env("CLAUDE_CONFIG_DIR", self.temp.0.join("usuario"))
            .env("CLAUDE_PROJECT_DIR", self.raiz())
            .env(
                "ROTEADOR_CONTINUIDADE_DIR",
                self.temp.0.join("continuidade"),
            )
            .env("ROTEADOR_CLASSIFICADOR", "gravado")
            .env("ROTEADOR_RESPOSTAS", self.temp.0.join("respostas.json"))
            .env("TYPESAFE_API_KEY", "chave-de-teste")
            .envs(self.extra.iter().map(|(a, b)| (a, b)))
            .current_dir(self.raiz())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // O filho pode sair sem ler a entrada.
        let _ = filho.stdin.take().unwrap().write_all(entrada.as_bytes());
        let s = filho.wait_with_output().unwrap();
        (
            s.status.code().unwrap_or(-1),
            String::from_utf8(s.stdout).unwrap(),
            String::from_utf8(s.stderr).unwrap(),
        )
    }
    /// Envia o evento da sessão `s1`; devolve a saída JSON (ou nulo).
    pub fn evento(&self, nome: &str, dados: Value) -> Value {
        let mut e = json!({"hook_event_name": nome, "session_id": "s1", "cwd": self.raiz()});
        for (k, v) in dados.as_object().unwrap() {
            e[k] = v.clone();
        }
        let (codigo, saida, erro) = self.rodar(&["hook"], &e.to_string());
        assert_eq!(codigo, 0, "{erro}");
        serde_json::from_str(&saida).unwrap_or(Value::Null)
    }
    pub fn responder(&self, respostas: Value) {
        fs::write(
            self.temp.0.join("respostas.json"),
            json!({"respostas": respostas}).to_string(),
        )
        .unwrap();
    }
    /// Mensagem do usuário, com o contexto injetado.
    pub fn mensagem(&self, texto: &str) -> String {
        let v = self.evento("UserPromptSubmit", json!({"prompt": texto}));
        let c = &v["hookSpecificOutput"]["additionalContext"];
        c.as_str().unwrap_or("").to_string()
    }
    pub fn json(&self, relativo: &str) -> Value {
        let texto = fs::read_to_string(self.estado().join(relativo)).unwrap();
        serde_json::from_str(&texto).unwrap()
    }
    /// ID da tarefa corrente da sessão `s1`.
    pub fn tarefa(&self) -> String {
        let s = self.json("sessoes/s1.json");
        s["tarefa_corrente"].as_str().unwrap().to_string()
    }
}
