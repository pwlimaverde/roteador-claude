//! Chave do classificador no `.env`: exigida, achada no projeto ou no usuário, nunca no git nem
//! na saída.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use roteador_ferramentas::corpus::Temporario;
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_roteador");
const SEGREDO: &str = "segredo-que-nao-pode-aparecer";

struct Ambiente {
    temp: Temporario,
}

impl Ambiente {
    /// Projeto git instalado pelo próprio `roteador instalar`.
    fn novo() -> Self {
        let a = Self {
            temp: Temporario::novo("roteador-segredos-").unwrap(),
        };
        fs::create_dir_all(a.projeto()).unwrap();
        a.git(&["init", "-q"]);
        let projeto = a.projeto().display().to_string();
        let (codigo, saida) = a.rodar(&["instalar", "--projeto", &projeto], "", &[]);
        assert_eq!(codigo, 0, "{saida}");
        a
    }
    fn projeto(&self) -> PathBuf {
        self.temp.0.join("projeto")
    }
    fn env_do_projeto(&self) -> PathBuf {
        self.projeto().join(".claude/roteador/.env")
    }
    fn git(&self, args: &[&str]) {
        let ok = Command::new("git")
            .args(args)
            .current_dir(self.projeto())
            .status()
            .unwrap();
        assert!(ok.success(), "git {args:?}");
    }
    fn rodar(&self, args: &[&str], entrada: &str, extra: &[(&str, &str)]) -> (i32, String) {
        let mut filho = Command::new(BIN)
            .args(args)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.temp.0.join("home"))
            .env("CLAUDE_CONFIG_DIR", self.temp.0.join("usuario"))
            .env("CLAUDE_PROJECT_DIR", self.projeto())
            .env(
                "CLAUDE_PLUGIN_ROOT",
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
            )
            .envs(extra.iter().copied())
            .current_dir(self.projeto())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // O filho pode sair sem ler a entrada.
        let _ = filho.stdin.take().unwrap().write_all(entrada.as_bytes());
        let saida = filho.wait_with_output().unwrap();
        let texto = format!(
            "{}{}",
            String::from_utf8_lossy(&saida.stdout),
            String::from_utf8_lossy(&saida.stderr)
        );
        assert!(!texto.contains(SEGREDO), "a chave vazou: {texto}");
        (saida.status.code().unwrap_or(-1), texto)
    }
    fn validar(&self) -> (i32, String) {
        self.rodar(&["validar"], "", &[])
    }
    fn aviso_no_inicio(&self, source: &str, extra: &[(&str, &str)]) -> Option<String> {
        let evento = json!({"hook_event_name": "SessionStart", "session_id": "s1",
            "source": source, "cwd": self.projeto()});
        let (codigo, saida) = self.rodar(&["hook"], &evento.to_string(), extra);
        assert_eq!(codigo, 0);
        let v: Value = serde_json::from_str(&saida).unwrap_or(Value::Null);
        v["systemMessage"].as_str().map(str::to_string)
    }
}

fn gravar_privado(caminho: &Path, texto: &str) {
    fs::create_dir_all(caminho.parent().unwrap()).unwrap();
    fs::write(caminho, texto).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(caminho, fs::Permissions::from_mode(0o600)).unwrap();
    }
}

#[test]
fn sem_chave_avisa_no_inicio_e_reprova_a_validacao() {
    let a = Ambiente::novo();
    let aviso = a.aviso_no_inicio("startup", &[]).expect("aviso");
    assert!(aviso.contains("TYPESAFE_API_KEY=..."), "{aviso}");
    assert_eq!(a.aviso_no_inicio("compact", &[]), None);
    let (codigo, saida) = a.validar();
    assert_eq!(codigo, 1, "{saida}");
    assert!(saida.contains("falta a chave do classificador"), "{saida}");
    // CI: sem chave, de propósito.
    let (codigo, saida) = a.rodar(&["validar", "--sem-chave"], "", &[]);
    assert_eq!(codigo, 0, "{saida}");
}

#[test]
fn chave_no_projeto_ou_no_usuario_basta() {
    for do_usuario in [false, true] {
        let a = Ambiente::novo();
        let arquivo = if do_usuario {
            a.temp.0.join("usuario/roteador/.env")
        } else {
            a.env_do_projeto()
        };
        gravar_privado(&arquivo, &format!("TYPESAFE_API_KEY={SEGREDO}\n"));
        assert_eq!(a.aviso_no_inicio("startup", &[]), None);
        let (codigo, saida) = a.validar();
        assert_eq!(codigo, 0, "{saida}");
        let (_, saida) = a.rodar(&["modo"], "", &[]);
        assert!(saida.contains("TYPESAFE_API_KEY: presente ("), "{saida}");
    }
}

#[test]
fn chave_no_ambiente_basta() {
    let a = Ambiente::novo();
    let extra = [("TYPESAFE_API_KEY", SEGREDO)];
    assert_eq!(a.aviso_no_inicio("startup", &extra), None);
}

/// Um repositório clonado não desvia a chave; o usuário pode autorizar outro endereço.
#[test]
fn outro_endereco_so_com_autorizacao_do_usuario() {
    let a = Ambiente::novo();
    let config = a.projeto().join(".claude/roteador/config.json");
    let texto = fs::read_to_string(&config).unwrap();
    fs::write(
        &config,
        texto.replace("https://api.typesafe.ai/", "https://outro.example/"),
    )
    .unwrap();
    let chave = format!("TYPESAFE_API_KEY={SEGREDO}\n");
    // No `.env` do projeto a autorização não vale: ele também pode vir no repositório.
    gravar_privado(
        &a.env_do_projeto(),
        &format!("{chave}ROTEADOR_JEV_URL=https://outro.example/\n"),
    );
    let (codigo, saida) = a.validar();
    assert_eq!(codigo, 1, "{saida}");
    assert!(saida.contains("não é o endereço oficial"), "{saida}");
    gravar_privado(
        &a.temp.0.join("usuario/roteador/.env"),
        "ROTEADOR_JEV_URL=https://outro.example/\n",
    );
    let (codigo, saida) = a.validar();
    assert_eq!(codigo, 0, "{saida}");
}

/// `/roteador:roteador off` depois de um `cd` vale para o projeto, não para a subpasta.
#[test]
fn modo_numa_subpasta_vale_para_o_projeto() {
    let a = Ambiente::novo();
    let sub = a.projeto().join("rust/src");
    fs::create_dir_all(&sub).unwrap();
    let saida = Command::new(BIN)
        .args(["modo", "off"])
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", a.temp.0.join("home"))
        .current_dir(&sub)
        .output()
        .unwrap();
    assert!(saida.status.success());
    let modo = fs::read_to_string(a.projeto().join(".claude/roteador/modo")).unwrap();
    assert_eq!(modo.trim(), "off");
    assert!(!sub.join(".claude").exists());
}

#[test]
fn instalar_cria_o_env_fora_do_git_e_nunca_o_sobrescreve() {
    let a = Ambiente::novo();
    let env = a.env_do_projeto();
    assert!(env.is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let modo = env.metadata().unwrap().permissions().mode();
        assert_eq!(modo & 0o777, 0o600);
    }
    let ignorado = Command::new("git")
        .args(["check-ignore", "-q", ".claude/roteador/.env"])
        .current_dir(a.projeto())
        .status()
        .unwrap();
    assert!(ignorado.success());
    gravar_privado(&env, &format!("TYPESAFE_API_KEY={SEGREDO}\n"));
    let projeto = a.projeto().display().to_string();
    let (codigo, _) = a.rodar(&["instalar", "--projeto", &projeto, "--forcar"], "", &[]);
    assert_eq!(codigo, 0);
    assert!(fs::read_to_string(&env).unwrap().contains(SEGREDO));
}

#[test]
fn env_no_git_e_reprovado() {
    let a = Ambiente::novo();
    gravar_privado(
        &a.env_do_projeto(),
        &format!("TYPESAFE_API_KEY={SEGREDO}\n"),
    );
    a.git(&["add", "-f", ".claude/roteador/.env"]);
    let (codigo, saida) = a.validar();
    assert_eq!(codigo, 1, "{saida}");
    assert!(saida.contains("está no git"), "{saida}");
}

#[cfg(unix)]
#[test]
fn env_aberto_a_outros_usuarios_e_reprovado() {
    use std::os::unix::fs::PermissionsExt;
    let a = Ambiente::novo();
    let env = a.env_do_projeto();
    gravar_privado(&env, &format!("TYPESAFE_API_KEY={SEGREDO}\n"));
    fs::set_permissions(&env, fs::Permissions::from_mode(0o644)).unwrap();
    let (codigo, saida) = a.validar();
    assert_eq!(codigo, 1, "{saida}");
    assert!(saida.contains("chmod 600"), "{saida}");
}

/// `avaliar` com os casos do plugin e o classificador gravado (sem rede).
#[test]
fn avaliar_roda_os_casos_e_falha_se_o_classificador_falhar() {
    let a = Ambiente::novo();
    let respostas = a.temp.0.join("respostas.json");
    let caminho = respostas.display().to_string();
    let extra = [
        ("ROTEADOR_CLASSIFICADOR", "gravado"),
        ("ROTEADOR_RESPOSTAS", caminho.as_str()),
    ];
    fs::write(&respostas, r#"{"respostas": {}}"#).unwrap();
    let (codigo, saida) = a.rodar(&["avaliar"], "", &extra);
    assert_eq!(codigo, 0, "{saida}");
    assert!(saida.contains("acerto de nível: "), "{saida}");
    fs::write(&respostas, r#"{"falha": "timeout"}"#).unwrap();
    let (codigo, saida) = a.rodar(&["avaliar"], "", &extra);
    assert_eq!(codigo, 1);
    assert!(saida.contains("FALHA (timeout)"), "{saida}");
    // Sem chave, nem tenta.
    let (codigo, saida) = a.rodar(&["avaliar"], "", &[]);
    assert_eq!(codigo, 1);
    assert!(saida.contains("falta a chave"), "{saida}");
}
