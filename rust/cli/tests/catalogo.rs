//! Descoberta de skills e agentes onde quer que o usuário os guarde.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use roteador_ferramentas::corpus::Temporario;
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_roteador");
/// Início da mensagem de retomada automática.
const CONTINUIDADE: &str = "[continuidade]";

fn escrever(caminho: &Path, texto: &str) {
    fs::create_dir_all(caminho.parent().unwrap()).unwrap();
    fs::write(caminho, texto).unwrap();
}

struct Casa(Temporario);

impl Casa {
    fn novo() -> Self {
        let c = Casa(Temporario::novo("roteador-catalogo-").unwrap());
        fs::create_dir_all(c.projeto()).unwrap();
        fs::create_dir_all(c.repositorio().join(".git")).unwrap();
        c.config(json!({}));
        c
    }
    fn repositorio(&self) -> PathBuf {
        self.0 .0.join("repo")
    }
    /// O projeto é uma subpasta do repositório.
    fn projeto(&self) -> PathBuf {
        self.repositorio().join("app")
    }
    fn usuario(&self) -> PathBuf {
        self.0 .0.join("usuario")
    }
    fn config(&self, catalogo: Value) {
        let modelo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modelos/config.json");
        let mut c: Value = serde_json::from_str(&fs::read_to_string(modelo).unwrap()).unwrap();
        for (k, v) in catalogo.as_object().unwrap() {
            c["catalogo"][k] = v.clone();
        }
        escrever(
            &self.projeto().join(".claude/roteador/config.json"),
            &c.to_string(),
        );
    }
    fn skill(&self, pasta: &Path, nome: &str, extra: &str) {
        escrever(
            &pasta.join(nome).join("SKILL.md"),
            &format!("---\nname: {nome}\ndescription: descrição de {nome}\n{extra}---\ncorpo\n"),
        );
    }
    fn agente(&self, arquivo: &Path, nome: &str) {
        escrever(
            arquivo,
            &format!("---\nname: {nome}\ndescription: papel de {nome}\n---\ncorpo\n"),
        );
    }
    fn rodar(&self, args: &[&str], entrada: Option<&Value>, respostas: Option<&Value>) -> String {
        let mut cmd = Command::new(BIN);
        cmd.args(args)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.0 .0.join("home"))
            .env("CLAUDE_CONFIG_DIR", self.usuario())
            .env("CLAUDE_PROJECT_DIR", self.projeto())
            .env("ROTEADOR_CONTINUIDADE_DIR", self.0 .0.join("continuidade"))
            .env("TYPESAFE_API_KEY", "chave-de-teste")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(r) = respostas {
            let arq = self.0 .0.join("respostas.json");
            escrever(&arq, &json!({"respostas": r}).to_string());
            cmd.env("ROTEADOR_CLASSIFICADOR", "gravado")
                .env("ROTEADOR_RESPOSTAS", arq);
        }
        let mut filho = cmd.spawn().unwrap();
        let texto = entrada.map(Value::to_string).unwrap_or_default();
        filho
            .stdin
            .take()
            .unwrap()
            .write_all(texto.as_bytes())
            .unwrap();
        let s = filho.wait_with_output().unwrap();
        assert!(s.status.success(), "{}", String::from_utf8_lossy(&s.stderr));
        String::from_utf8(s.stdout).unwrap()
    }
    fn catalogo(&self) -> Value {
        serde_json::from_str(&self.rodar(&["catalogo", "--json"], None, None)).unwrap()
    }
    fn plugin(&self, habilitado: bool) -> PathBuf {
        let raiz = self.usuario().join("plugins/cache/m/p/1.0");
        escrever(
            &raiz.join(".claude-plugin/plugin.json"),
            r#"{"name": "meu", "skills": ["./extra", "../fora"], "agents": "./papeis/um.md"}"#,
        );
        escrever(
            &self.usuario().join("plugins/installed_plugins.json"),
            &json!({"version": 2, "plugins": {"p@m": [{"scope": "user", "installPath": raiz}]}})
                .to_string(),
        );
        escrever(
            &self.usuario().join("settings.json"),
            &json!({"enabledPlugins": {"p@m": habilitado}, "skillOverrides": {"desligada": "off"}})
                .to_string(),
        );
        raiz
    }
    /// Transcrição com a lista que o Claude Code registra.
    fn transcricao(&self, skills: &[(&str, &str)], agentes: &[&str]) -> PathBuf {
        let arq = self.0 .0.join("sessao.jsonl");
        let nomes: Vec<&str> = skills.iter().map(|s| s.0).collect();
        let conteudo: Vec<String> = skills.iter().map(|(n, d)| format!("- {n}: {d}")).collect();
        let linhas: Vec<String> = agentes
            .iter()
            .map(|n| format!("- {n}: papel (Tools: *)"))
            .collect();
        let anexos = [
            json!({"type": "attachment", "attachment": {"type": "agent_listing_delta",
                "isInitial": true, "addedTypes": agentes, "addedLines": linhas,
                "removedTypes": [], "builtInTypes": ["Explore"]}}),
            json!({"type": "attachment", "attachment": {"type": "skill_listing",
                "isInitial": true, "names": nomes, "content": conteudo.join("\n")}}),
        ];
        escrever(&arq, &format!("{}\n{}\n", anexos[0], anexos[1]));
        arq
    }
    fn mensagem(&self, transcricao: Option<&Path>, texto: &str, respostas: &Value) -> String {
        let mut e =
            json!({"hook_event_name": "UserPromptSubmit", "session_id": "s", "prompt": texto});
        if let Some(t) = transcricao {
            e["transcript_path"] = json!(t);
        }
        let saida = self.rodar(&["hook"], Some(&e), Some(respostas));
        let v: Value = serde_json::from_str(&saida).unwrap_or(Value::Null);
        v["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap_or("")
            .to_string()
    }
}

fn escolha(skill: &str) -> Value {
    json!({"skill": {"choice": skill, "confidence": 0.99, "probabilities": {skill: 0.99}}})
}

#[test]
fn acha_em_todos_os_locais_do_claude_code() {
    let c = Casa::novo();
    c.skill(&c.projeto().join(".claude/skills"), "do-projeto", "");
    c.skill(&c.repositorio().join(".claude/skills"), "da-raiz", "");
    c.skill(&c.usuario().join("skills"), "do-usuario", "");
    c.skill(&c.usuario().join("skills"), "desligada", "");
    c.skill(
        &c.usuario().join("skills"),
        "manual",
        "disable-model-invocation: true\n",
    );
    escrever(
        &c.projeto().join(".claude/commands/comando.md"),
        "---\ndescription: um comando\n---\n",
    );
    c.agente(&c.usuario().join("agents/sub/x.md"), "Agente Fundo");
    escrever(&c.projeto().join(".claude/agents/LEIAME.md"), "sem nome\n");
    // Fora do repositório: não é lido.
    c.skill(&c.0 .0.join(".claude/skills"), "de-fora", "");
    let raiz = c.plugin(true);
    c.skill(&raiz.join("skills"), "padrao", "");
    c.skill(&raiz.join("extra"), "somada", "");
    c.skill(&raiz.parent().unwrap().join("fora"), "escapou", "");
    c.agente(&raiz.join("papeis/um.md"), "um");
    c.agente(&raiz.join("agents/ignorado.md"), "ignorado");

    let cat = c.catalogo();
    let mut skills: Vec<&String> = cat["skills"].as_object().unwrap().keys().collect();
    skills.sort();
    assert_eq!(
        skills,
        [
            "comando",
            "da-raiz",
            "do-projeto",
            "do-usuario",
            "meu:padrao",
            "meu:somada"
        ]
    );
    let mut agentes: Vec<&String> = cat["especialistas"].as_object().unwrap().keys().collect();
    agentes.sort();
    assert_eq!(agentes, ["Agente Fundo", "general-purpose", "meu:um"]);
    let fora = cat["skills_omitidas"].as_object().unwrap();
    assert!(fora.contains_key("manual") && fora.contains_key("desligada"));

    c.plugin(false);
    assert!(c.catalogo()["skills"].get("meu:padrao").is_none());
}

#[test]
fn pasta_do_usuario_e_lida_pelo_caminho() {
    let c = Casa::novo();
    let minhas = c.0 .0.join("home/minhas");
    c.skill(&minhas.join("skills"), "caseira", "");
    c.agente(&minhas.join("agents/a.md"), "Caseiro");
    c.skill(&c.projeto().join("docs/ia"), "relativa", "");
    c.config(json!({"pastas": ["~/minhas", "docs/ia"]}));
    let cat = c.catalogo();
    assert!(cat["skills"].get("relativa").is_some());
    assert!(cat["especialistas"].get("Caseiro").is_some());
    let texto = c.mensagem(None, "faz a coisa caseira", &escolha("caseira"));
    assert!(texto.contains("Leia e siga `"), "{texto}");
    assert!(texto.contains("minhas/skills/caseira/SKILL.md"), "{texto}");
}

#[test]
fn lista_da_sessao_completa_e_filtra_a_descoberta() {
    let c = Casa::novo();
    c.skill(&c.usuario().join("skills"), "carregada", "");
    c.skill(&c.usuario().join("skills"), "bloqueada", "");
    c.agente(&c.projeto().join(".context/agents/p.md"), "x");
    let t = c.transcricao(
        &[
            ("carregada", "descrição de carregada"),
            ("conta:pdf", "mexe em pdf"),
            ("outra:pdf-copia", "mexe em pdf"),
            ("roteador:roteador-uso", "uso"),
        ],
        &["Explore", "Meu Agente"],
    );
    // Skill que não está em pasta nenhuma: chamada pela ferramenta Skill.
    let texto = c.mensagem(Some(&t), "junta os pdfs", &escolha("conta:pdf"));
    assert!(
        texto.contains("Invoque a skill `conta:pdf` com a ferramenta Skill"),
        "{texto}"
    );
    let cat = c.catalogo();
    let skills = cat["skills"].as_object().unwrap();
    assert!(skills.contains_key("conta:pdf") && !skills.contains_key("outra:pdf-copia"));
    assert!(!skills.contains_key("roteador:roteador-uso"));
    assert!(cat["especialistas"].get("Meu Agente").is_some());
    assert!(cat["especialistas"].get("Explore").is_none());
    // `$pdf` acha a skill pelo nome curto; a que a sessão não carregou não é oferecida.
    let texto = c.mensagem(Some(&t), "$pdf junta", &json!({}));
    assert!(texto.contains("`conta:pdf`"), "{texto}");
    let texto = c.mensagem(Some(&t), "$bloqueada faz", &json!({}));
    assert!(!texto.contains("Skill indicada"), "{texto}");
}

#[test]
fn agente_que_o_claude_code_nao_carregou_e_lido_do_arquivo() {
    let c = Casa::novo();
    let papeis = c.0 .0.join("papeis");
    c.agente(&papeis.join("agents/revisor.md"), "Revisor");
    c.config(json!({"pastas": [papeis]}));
    c.rodar(&["modo", "on"], None, None);
    let r = json!({"nivel": {"choice": "rotina", "confidence": 0.9},
                   "especialista": {"choice": "Revisor", "confidence": 0.95}});
    let texto = c.mensagem(None, "revisa o texto", &r);
    assert!(texto.contains("`general-purpose` com `model:"), "{texto}");
    assert!(
        texto.contains("O papel `Revisor` não está carregado"),
        "{texto}"
    );
    assert!(texto.contains("revisor.md"), "{texto}");
}

#[test]
fn descoberta_desligada_usa_so_as_fontes() {
    let c = Casa::novo();
    c.skill(&c.projeto().join(".claude/skills"), "do-projeto", "");
    c.skill(&c.usuario().join("skills"), "do-usuario", "");
    c.config(json!({"descoberta": false, "fontes": ["claude"]}));
    let cat = c.catalogo();
    assert_eq!(cat["skills"].as_object().unwrap().len(), 1);
}

#[test]
fn skill_de_uso_manual_so_por_pedido_explicito() {
    let c = Casa::novo();
    let manual = "disable-model-invocation: true\n";
    let minhas = c.0 .0.join("minhas");
    c.skill(&minhas, "publicar", manual);
    c.skill(&c.projeto().join(".context/skills"), "faturar", manual);
    c.skill(&c.projeto().join(".claude/skills"), "deploy", manual);
    c.config(json!({"pastas": [minhas]}));
    let cat = c.catalogo();
    for nome in ["publicar", "faturar", "deploy"] {
        assert!(cat["skills"].get(nome).is_none(), "{nome}");
        assert!(cat["skills_omitidas"].get(nome).is_some(), "{nome}");
        // A ferramenta Skill a recusaria: é lida do arquivo.
        let texto = c.mensagem(None, &format!("${nome} faz isso"), &json!({}));
        assert!(texto.contains("Leia e siga `"), "{texto}");
        assert!(texto.contains(&format!("{nome}/SKILL.md")), "{texto}");
    }
}

#[test]
fn ordem_das_fontes_vale_com_a_descoberta() {
    let c = Casa::novo();
    for (pasta, texto) in [(".claude", "a do claude"), (".context", "a do dotcontext")] {
        escrever(
            &c.projeto().join(pasta).join("skills/dupla/SKILL.md"),
            &format!("---\nname: dupla\ndescription: {texto}\n---\n"),
        );
    }
    c.config(json!({"fontes": ["claude", "dotcontext"]}));
    assert_eq!(c.catalogo()["skills"]["dupla"], "a do claude");
    c.config(json!({"fontes": ["dotcontext", "claude"]}));
    assert_eq!(c.catalogo()["skills"]["dupla"], "a do dotcontext");
}

#[test]
fn skill_herdada_que_sumiu_nao_e_indicada() {
    let c = Casa::novo();
    let com = c.transcricao(&[("conta:pdf", "mexe em pdf")], &["Meu"]);
    let texto = c.mensagem(Some(&com), "junta os pdfs", &escolha("conta:pdf"));
    assert!(texto.contains("`conta:pdf`"), "{texto}");
    let sem = c.transcricao(&[("outra", "outra coisa")], &["Meu"]);
    let texto = c.mensagem(Some(&sem), CONTINUIDADE, &json!({}));
    assert!(texto.contains("[retomada]"), "{texto}");
    assert!(!texto.contains("conta:pdf"), "{texto}");
}

#[test]
fn retomada_mantem_o_papel_lido_do_arquivo() {
    let c = Casa::novo();
    let papeis = c.0 .0.join("papeis");
    c.agente(&papeis.join("agents/revisor.md"), "Revisor");
    c.config(json!({"pastas": [papeis]}));
    c.rodar(&["modo", "on"], None, None);
    let r = json!({"nivel": {"choice": "rotina", "confidence": 0.9},
                   "especialista": {"choice": "Revisor", "confidence": 0.95}});
    c.mensagem(None, "revisa o texto", &r);
    escrever(
        &c.0 .0.join("continuidade/estado.json"),
        &json!({"sessoes": {"s": {"limite": {"despacho":
            {"subagent_type": "general-purpose", "agent_id": "a1"}}}}})
        .to_string(),
    );
    let texto = c.mensagem(None, CONTINUIDADE, &json!({}));
    assert!(texto.contains("O papel `Revisor`"), "{texto}");
}

#[test]
fn agente_da_biblioteca_na_primeira_mensagem() {
    let c = Casa::novo();
    for nome in ["So Arquivo", "Carregado"] {
        escrever(
            &c.projeto().join(format!(".context/agents/{nome}.md")),
            &format!("---\ntype: agent\nname: {nome}\ndescription: papel\n---\n"),
        );
    }
    c.agente(&c.projeto().join(".claude/agents/c.md"), "Carregado");
    let locais = c.catalogo()["locais_agentes"].clone();
    assert_eq!(locais["So Arquivo"]["por_arquivo"], true);
    assert_eq!(locais["Carregado"]["por_arquivo"], false);
}

#[test]
fn prefixo_do_plugin_nao_se_repete() {
    let c = Casa::novo();
    let raiz = c.plugin(true);
    escrever(
        &raiz.join("skills/x/SKILL.md"),
        "---\nname: meu:fancy\ndescription: d\n---\n",
    );
    let skills = c.catalogo()["skills"].clone();
    assert!(skills.get("meu:fancy").is_some(), "{skills}");
}

#[test]
fn validar_aceita_nome_curto_e_skill_ja_omitida() {
    let c = Casa::novo();
    let raiz = c.plugin(true);
    c.skill(&raiz.join("skills"), "pdf", "");
    c.skill(
        &c.usuario().join("skills"),
        "manual",
        "disable-model-invocation: true\n",
    );
    let validar = |fora: Value| {
        c.config(json!({"fora_do_classificador": fora}));
        let s = Command::new(BIN)
            .args(["validar", "--sem-chave"])
            .env("HOME", c.0 .0.join("home"))
            .env("CLAUDE_CONFIG_DIR", c.usuario())
            .env("CLAUDE_PROJECT_DIR", c.projeto())
            .output()
            .unwrap();
        String::from_utf8(s.stdout).unwrap()
    };
    let ok = validar(json!(["pdf", "manual"]));
    assert!(!ok.contains("skills_fora_do_classificador"), "{ok}");
    let erro = validar(json!(["inexistente"]));
    assert!(
        erro.contains("aviso: configuração skills_fora_do_classificador: skill `inexistente`"),
        "{erro}"
    );
}

#[test]
fn env_do_usuario_tira_skill_do_classificador() {
    let c = Casa::novo();
    c.skill(&c.usuario().join("skills"), "sempre-ativa", "");
    c.skill(&c.usuario().join("skills"), "normal", "");
    escrever(
        &c.usuario().join("roteador/.env"),
        "ROTEADOR_FORA_DO_CLASSIFICADOR=sempre-ativa, outra\n",
    );
    // A lista do projeto soma à do usuário.
    c.skill(&c.usuario().join("skills"), "do-projeto", "");
    escrever(
        &c.projeto().join(".claude/roteador/.env"),
        "ROTEADOR_FORA_DO_CLASSIFICADOR=do-projeto\n",
    );
    let cat = c.catalogo();
    assert!(cat["skills"].get("normal").is_some());
    assert!(cat["skills"].get("sempre-ativa").is_none());
    assert!(cat["skills"].get("do-projeto").is_none());
    // O pedido explícito continua valendo.
    let texto = c.mensagem(None, "$sempre-ativa faz", &json!({}));
    assert!(texto.contains("`sempre-ativa`"), "{texto}");
}

#[test]
fn stub_manual_nao_esconde_a_skill_da_biblioteca() {
    let c = Casa::novo();
    c.skill(&c.projeto().join(".context/skills"), "investigar", "");
    escrever(
        &c.projeto().join(".claude/commands/investigar.md"),
        "---\ndescription: stub\ndisable-model-invocation: true\n---\n",
    );
    for fontes in [["claude", "dotcontext"], ["dotcontext", "claude"]] {
        c.config(json!({"fontes": fontes}));
        let cat = c.catalogo();
        assert_eq!(cat["skills"]["investigar"], "descrição de investigar");
        assert!(cat["skills_omitidas"].get("investigar").is_none());
    }
}

#[test]
fn nome_exato_vence_o_curto_e_curto_repetido_nao_vale() {
    let c = Casa::novo();
    let raiz = c.plugin(true);
    c.skill(&raiz.join("skills"), "deploy", "");
    c.skill(&raiz.join("skills"), "unica", "");
    c.skill(
        &c.usuario().join("skills"),
        "deploy",
        "disable-model-invocation: true\nwhen_to_use: outra\n",
    );
    let texto = c.mensagem(None, "$deploy publica", &json!({}));
    assert!(texto.contains("Skill indicada: `deploy`"), "{texto}");
    let texto = c.mensagem(None, "$unica faz", &json!({}));
    assert!(texto.contains("`meu:unica`"), "{texto}");
    let t = c.transcricao(&[("a:pdf", "um"), ("b:pdf", "dois")], &["Meu"]);
    let texto = c.mensagem(Some(&t), "$pdf junta", &json!({}));
    assert!(!texto.contains("Skill indicada"), "{texto}");
}

#[test]
fn skill_desligada_nao_volta_pela_heranca() {
    let c = Casa::novo();
    c.config(json!({"fontes": ["claude"]}));
    c.skill(&c.projeto().join(".claude/skills"), "xis", "");
    let texto = c.mensagem(None, "faz a xis", &escolha("xis"));
    assert!(texto.contains("`xis`"), "{texto}");
    escrever(
        &c.projeto().join(".claude/settings.json"),
        r#"{"skillOverrides": {"xis": "off"}}"#,
    );
    let texto = c.mensagem(None, CONTINUIDADE, &json!({}));
    assert!(
        texto.contains("[retomada]") && !texto.contains("[seletor de skill]"),
        "{texto}"
    );
}

#[test]
fn segredo_na_descricao_da_biblioteca_nao_sai() {
    let c = Casa::novo();
    c.config(json!({"fontes": ["dotcontext"]}));
    let base = c.projeto().join(".context");
    escrever(
        &base.join("skills/deploy/SKILL.md"),
        "---\nname: deploy\ndescription: usa --password hunter2fake no deploy\n---\ncorpo\n",
    );
    escrever(
        &base.join("agents/ops.md"),
        "---\ntype: agent\nname: Ops\ndescription: entra com a senha é hunter2fake\n---\ncorpo\n",
    );
    let bruto = c.rodar(&["catalogo", "--json"], None, None);
    assert!(!bruto.contains("hunter2fake"), "{bruto}");
    let cat: Value = serde_json::from_str(&bruto).unwrap();
    assert!(cat["skills"]["deploy"]
        .as_str()
        .unwrap()
        .contains("<segredo>"));
    assert!(cat["especialistas"]["Ops"]
        .as_str()
        .unwrap()
        .contains("<segredo>"));
}
