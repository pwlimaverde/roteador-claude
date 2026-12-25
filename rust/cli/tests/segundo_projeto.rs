//! Simulação do segundo projeto:
//! instala o roteador num projeto novo, sem dotcontext, roteia uma mensagem, retoma a mesma
//! tarefa e confere o que é versionável. Tudo num diretório temporário, sem rede e com o
//! classificador gravado.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use roteador_ferramentas::corpus::Temporario;
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_roteador");

fn raiz_do_plugin() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn escrever(caminho: &Path, texto: &str) {
    fs::create_dir_all(caminho.parent().unwrap()).unwrap();
    fs::write(caminho, texto).unwrap();
}

fn ler_json(caminho: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(caminho).unwrap()).unwrap()
}

struct Ambiente {
    temp: Temporario,
    proj: PathBuf,
}

impl Ambiente {
    fn env(&self) -> Vec<(&'static str, String)> {
        let base = &self.temp.0;
        vec![
            ("PATH", std::env::var("PATH").unwrap_or_default()),
            ("LANG", "C.UTF-8".into()),
            ("HOME", base.join("home").display().to_string()),
            (
                "CLAUDE_CONFIG_DIR",
                base.join("claude").display().to_string(),
            ),
            ("CLAUDE_PROJECT_DIR", self.proj.display().to_string()),
            (
                "ROTEADOR_CONTINUIDADE_DIR",
                base.join("continuidade").display().to_string(),
            ),
            ("ROTEADOR_MACHINE", "SIM".into()),
            ("ROTEADOR_CLASSIFICADOR", "gravado".into()),
            (
                "ROTEADOR_RESPOSTAS",
                base.join("respostas.json").display().to_string(),
            ),
            (
                "ROTEADOR_CONTINUIDADE_CLAUDE",
                base.join("claude-inexistente").display().to_string(),
            ),
            // O binário de teste fica em `rust/target/`: a raiz do plugin é declarada.
            ("CLAUDE_PLUGIN_ROOT", raiz_do_plugin().display().to_string()),
        ]
    }

    /// Roda o binário com argumentos e entrada; devolve (código, stdout).
    fn cli(&self, args: &[&str], entrada: &str) -> (i32, String) {
        let mut cmd = Command::new(BIN);
        cmd.args(args)
            .env_clear()
            .envs(self.env())
            .current_dir(&self.proj)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut filho = cmd.spawn().unwrap();
        filho
            .stdin
            .take()
            .unwrap()
            .write_all(entrada.as_bytes())
            .unwrap();
        let saida = filho.wait_with_output().unwrap();
        (
            saida.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&saida.stdout).into_owned(),
        )
    }

    /// Evento de gancho: o Claude Code sempre manda `cwd`.
    fn gancho(&self, evento: Value) -> String {
        let mut evento = evento;
        evento["cwd"] = json!(self.proj.display().to_string());
        let (codigo, saida) = self.cli(&["hook"], &evento.to_string());
        assert_eq!(codigo, 0, "gancho saiu com {codigo}");
        saida
    }

    fn git(&self, args: &[&str]) -> String {
        let saida = Command::new("git")
            .args(args)
            .current_dir(&self.proj)
            .output()
            .unwrap();
        String::from_utf8_lossy(&saida.stdout).into_owned()
    }
}

fn preparar() -> Ambiente {
    let temp = Temporario::novo("roteador-sim-").unwrap();
    let proj = temp.0.join("meu-app");
    fs::create_dir_all(temp.0.join("home")).unwrap();
    fs::create_dir_all(temp.0.join("claude")).unwrap();
    escrever(
        &proj.join(".claude/skills/revisar-codigo/SKILL.md"),
        "---\nname: revisar-codigo\ndescription: Revisão de código antes do merge, procurando defeitos de correção.\n---\nRevise o diff.\n",
    );
    escrever(
        &proj.join(".claude/agents/backend.md"),
        "---\nname: backend\ndescription: Implementa e corrige o servidor (API, banco, filas).\n---\nEspecialista de backend.\n",
    );
    let ambiente = Ambiente { temp, proj };
    let init = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&ambiente.proj)
        .status()
        .unwrap();
    assert!(init.success(), "git init falhou");
    ambiente
}

fn respostas(ambiente: &Ambiente, corpo: Value) {
    fs::write(ambiente.temp.0.join("respostas.json"), corpo.to_string()).unwrap();
}

#[test]
fn segundo_projeto_instala_roteia_retoma_e_versiona_so_o_certo() {
    let amb = preparar();
    let estado = amb.proj.join(".claude/roteador");

    // 1. instalar
    let (codigo, saida) = amb.cli(
        &["instalar", "--projeto", &amb.proj.display().to_string()],
        "",
    );
    assert_eq!(codigo, 0, "{saida}");
    for arquivo in ["config.json", "regras.md", ".gitignore"] {
        assert!(estado.join(arquivo).is_file(), "faltou {arquivo}");
    }
    let config = ler_json(&estado.join("config.json"));
    assert_eq!(
        config["catalogo"]["fontes"],
        json!(["claude"]),
        "fontes do catálogo"
    );

    // 2. início de sessão: regras injetadas
    let saida = amb.gancho(
        json!({"hook_event_name": "SessionStart", "session_id": "s1", "source": "startup"}),
    );
    assert!(
        saida.contains("regras do projeto"),
        "SessionStart sem regras: {saida}"
    );

    // 3. primeira mensagem: tarefa nova, roteada
    let (codigo, _) = amb.cli(&["modo", "on"], "");
    assert_eq!(codigo, 0);
    respostas(
        &amb,
        json!({"respostas": {
            "nivel": {"choice": "rotina", "confidence": 0.9},
            "risco": {"noul": 0.1},
            "especialista": {"choice": "backend", "confidence": 0.9},
            "skill": {"choice": "nenhuma", "confidence": 0.9, "probabilities": {"nenhuma": 0.9}},
            "entregavel_texto": {"noul": 0.1},
            "tarefa": {"choice": "nova", "confidence": 0.9}
        }}),
    );
    let saida = amb.gancho(
        json!({"hook_event_name": "UserPromptSubmit", "session_id": "s1",
                                  "prompt": "cria o endpoint de exportação de pedidos"}),
    );
    let sessao = ler_json(&estado.join("sessoes/s1.json"));
    let tid = sessao["tarefa_corrente"].as_str().unwrap_or("").to_string();
    assert!(
        tid.starts_with("T-") && tid.len() == 15,
        "sem tarefa corrente: {tid}"
    );
    assert!(saida.contains(&tid), "contexto sem o ID da tarefa");

    // 4. segunda mensagem: retomada da mesma tarefa
    respostas(
        &amb,
        json!({"respostas": {
            "nivel": {"choice": "simples", "confidence": 0.9},
            "risco": {"noul": 0.1},
            "especialista": {"choice": "backend", "confidence": 0.9},
            "skill": {"choice": "nenhuma", "confidence": 0.9, "probabilities": {"nenhuma": 0.9}},
            "entregavel_texto": {"noul": 0.1},
            "tarefa": {"choice": tid, "confidence": 0.85}
        }}),
    );
    amb.gancho(json!({"hook_event_name": "UserPromptSubmit", "session_id": "s1", "prompt": "ok, pode seguir"}));
    let sessao = ler_json(&estado.join("sessoes/s1.json"));
    assert_eq!(
        sessao["tarefa_corrente"],
        json!(tid),
        "não retomou a tarefa"
    );
    let linhas = fs::read_to_string(estado.join("decisoes.jsonl")).unwrap();
    let ultima: Value = serde_json::from_str(linhas.lines().last().unwrap()).unwrap();
    assert_eq!(ultima["tarefa_motivo"], json!("escolha"));
    let indice = ler_json(&estado.join("tarefas/indice.json"));
    assert_eq!(
        indice["tarefas"].as_object().map(|m| m.len()),
        Some(1),
        "criou tarefa a mais"
    );

    // 5. comandos
    let (codigo, saida) = amb.cli(&["tarefa", "listar"], "");
    assert_eq!(codigo, 0);
    assert!(saida.contains(&tid), "listar sem a tarefa: {saida}");
    let (codigo, _) = amb.cli(&["status-linha"], "{\"session_id\":\"s1\"}");
    assert_eq!(codigo, 0);
    let (codigo, _) = amb.cli(&["tarefa", "fechar", &tid], "");
    assert_eq!(codigo, 0);
    let tarefa = ler_json(&estado.join(format!("tarefas/{tid}.json")));
    assert_eq!(tarefa["estado"], json!("concluida"));

    // 6. só configuração e regras são versionáveis
    for arquivo in ["config.json", "regras.md"] {
        let rc = Command::new("git")
            .args(["check-ignore", "-q", &format!(".claude/roteador/{arquivo}")])
            .current_dir(&amb.proj)
            .status()
            .unwrap();
        assert!(!rc.success(), "{arquivo} está ignorado e não deveria");
    }
    for dado in [
        "tarefas/indice.json",
        "sessoes/s1.json",
        "decisoes.jsonl",
        "modo",
        "status.txt",
    ] {
        let rc = Command::new("git")
            .args(["check-ignore", "-q", &format!(".claude/roteador/{dado}")])
            .current_dir(&amb.proj)
            .status()
            .unwrap();
        assert!(rc.success(), "{dado} não está ignorado");
    }
    let versionaveis = amb.git(&["add", "-A", "-n", ".claude/roteador"]);
    let mut nomes: Vec<String> = versionaveis
        .lines()
        .filter_map(|l| l.strip_prefix("add '").and_then(|r| r.strip_suffix('\'')))
        .map(str::to_string)
        .collect();
    nomes.sort();
    assert_eq!(
        nomes,
        vec![
            ".claude/roteador/.gitignore",
            ".claude/roteador/config.json",
            ".claude/roteador/regras.md"
        ],
        "versionáveis inesperados"
    );
}

#[test]
fn skill_escolhida_aponta_para_um_arquivo_que_existe() {
    let amb = preparar();
    let (codigo, saida) = amb.cli(
        &["instalar", "--projeto", &amb.proj.display().to_string()],
        "",
    );
    assert_eq!(codigo, 0, "{saida}");
    respostas(
        &amb,
        json!({"respostas": {
            "nivel": {"choice": "rotina", "confidence": 0.9},
            "risco": {"noul": 0.1},
            "especialista": {"choice": "backend", "confidence": 0.9},
            "skill": {"choice": "revisar-codigo", "confidence": 0.95,
                      "probabilities": {"revisar-codigo": 0.95}},
            "entregavel_texto": {"noul": 0.1},
            "tarefa": {"choice": "nova", "confidence": 0.9}
        }}),
    );
    for modo in ["skills", "on"] {
        amb.cli(&["modo", modo], "");
        let saida = amb.gancho(
            json!({"hook_event_name": "UserPromptSubmit", "session_id": modo,
                                      "prompt": "revisa o diff antes do merge"}),
        );
        assert!(
            saida.contains("`.claude/skills/revisar-codigo/SKILL.md`"),
            "{modo}: {saida}"
        );
        assert!(!saida.contains(".context/"), "{modo}: {saida}");
    }
}

#[test]
fn configuracao_antiga_sem_a_chave_regras_ainda_recebe_as_regras() {
    let amb = preparar();
    let modelo = raiz_do_plugin().join("config/roteador.config.json");
    let destino = amb.proj.join(".claude/roteador.config.json");
    fs::copy(modelo, &destino).unwrap();
    let mut config = ler_json(&destino);
    config.as_object_mut().unwrap().remove("regras");
    escrever(&destino, &config.to_string());
    respostas(&amb, json!({"falha": "timeout"}));
    let evento = json!({"hook_event_name": "UserPromptSubmit", "session_id": "s1",
                        "prompt": "corrige o bug do login"});
    escrever(
        &amb.proj.join(".claude/roteador/regras.md"),
        "[regra] nada de deploy de produção\n",
    );
    let saida = amb.gancho(evento);
    assert!(saida.contains("nada de deploy de produção"), "{saida}");
}

/// Projeto só com `regras.md`, sem `config.json`: as regras valem mesmo com o modelo do plugin.
#[test]
fn regras_valem_sem_arquivo_de_configuracao() {
    let temp = Temporario::novo("roteador-regras-").unwrap();
    let proj = temp.0.join("projeto");
    escrever(
        &proj.join(".claude/roteador/regras.md"),
        "[regra] só do projeto\n",
    );
    let amb = Ambiente { temp, proj };
    let evento = json!({"hook_event_name": "SessionStart", "source": "startup",
        "session_id": "s", "cwd": amb.proj.display().to_string()});
    let (rc, saida) = amb.cli(&["hook"], &evento.to_string());
    assert_eq!(rc, 0);
    assert!(saida.contains("[regra] só do projeto"), "{saida}");
}

/// Projeto aberto por um link: o Claude Code informa o caminho do link, o motor resolve o real.
#[cfg(unix)]
#[test]
fn projeto_aberto_por_link_recebe_as_regras() {
    let temp = Temporario::novo("roteador-link-").unwrap();
    let real = temp.0.join("real");
    escrever(
        &real.join(".claude/roteador/regras.md"),
        "[regra] pelo link\n",
    );
    let proj = temp.0.join("link");
    std::os::unix::fs::symlink(&real, &proj).unwrap();
    let amb = Ambiente { temp, proj };
    let evento = json!({"hook_event_name": "SessionStart", "source": "startup",
        "session_id": "s", "cwd": amb.proj.display().to_string()});
    let (_, saida) = amb.cli(&["hook"], &evento.to_string());
    assert!(saida.contains("[regra] pelo link"), "{saida}");
}
