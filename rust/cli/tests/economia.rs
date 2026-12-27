//! Economia da sessão principal: compactação, resposta direta e instruções do resumo.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use roteador_ferramentas::corpus::Temporario;
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Casa(Temporario);

impl Casa {
    fn novo() -> Self {
        let c = Casa(Temporario::novo("roteador-economia-").unwrap());
        let modelo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modelos/config.json");
        let estado = c.projeto().join(".claude/roteador");
        fs::create_dir_all(&estado).unwrap();
        fs::create_dir_all(c.0 .0.join("usuario")).unwrap();
        fs::copy(modelo, estado.join("config.json")).unwrap();
        c
    }
    fn projeto(&self) -> PathBuf {
        self.0 .0.join("app")
    }
    fn ajustes(&self) -> PathBuf {
        self.0 .0.join("usuario/settings.json")
    }
    fn rodar(&self, args: &[&str], entrada: &str) -> (i32, String) {
        let mut filho = Command::new(env!("CARGO_BIN_EXE_roteador"))
            .args(args)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.0 .0.join("home"))
            .env("CLAUDE_CONFIG_DIR", self.0 .0.join("usuario"))
            .env("CLAUDE_PROJECT_DIR", self.projeto())
            .env(
                "CLAUDE_PLUGIN_ROOT",
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."),
            )
            .env("ROTEADOR_CONTINUIDADE_DIR", self.0 .0.join("continuidade"))
            .env("TYPESAFE_API_KEY", "chave-de-teste")
            .env("ROTEADOR_CLASSIFICADOR", "gravado")
            .env("ROTEADOR_RESPOSTAS", self.0 .0.join("respostas.json"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = filho.stdin.take().unwrap();
        let _ = stdin.write_all(entrada.as_bytes());
        drop(stdin);
        let s = filho.wait_with_output().unwrap();
        (
            s.status.code().unwrap(),
            String::from_utf8(s.stdout).unwrap(),
        )
    }
    fn janela(&self) -> Value {
        let v: Value = serde_json::from_str(&fs::read_to_string(self.ajustes()).unwrap()).unwrap();
        v["modelSettings"][OPUS]["autoCompactWindow"].clone()
    }
    /// Contexto injetado para uma mensagem, com a sessão num modelo e tamanho dados.
    fn mensagem(&self, modelo: &str, tokens: u64, nivel: &str, texto: f64) -> String {
        let saida = self.enviar(modelo, tokens, nivel, texto);
        let v: Value = serde_json::from_str(&saida).unwrap();
        v["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .to_string()
    }
    /// Saída crua do gancho para a mesma mensagem.
    fn enviar(&self, modelo: &str, tokens: u64, nivel: &str, texto: f64) -> String {
        let t = self.0 .0.join("t.jsonl");
        let fala = json!({"type": "assistant", "message": {"model": modelo,
            "usage": {"input_tokens": 0, "cache_read_input_tokens": tokens}}});
        fs::write(&t, format!("{fala}\n")).unwrap();
        fs::write(
            self.0 .0.join("respostas.json"),
            json!({"respostas": {
                "nivel": {"choice": nivel, "confidence": 0.99},
                "especialista": {"choice": "general-purpose", "confidence": 0.9},
                "risco": {"noul": 0.0}, "entregavel_texto": {"noul": texto}}})
            .to_string(),
        )
        .unwrap();
        let e = json!({"hook_event_name": "UserPromptSubmit", "session_id": "s",
            "prompt": "o que significa esse erro?", "transcript_path": t});
        self.rodar(&["hook"], &e.to_string()).1
    }
    fn ultima_linha(&self, arquivo: &str) -> Value {
        let arq = self.projeto().join(".claude/roteador").join(arquivo);
        let texto = fs::read_to_string(arq).unwrap();
        serde_json::from_str(texto.lines().last().unwrap()).unwrap()
    }
}

const HAIKU: &str = "claude-haiku-5-5";
const OPUS: &str = "claude-opus-5-6";

#[test]
fn ligar_aplica_o_limite_sem_perder_ajustes() {
    let c = Casa::novo();
    let antes = json!({"env": {"X": "1"}, "modelSettings": {OPUS: {"effortLevel": "low"},
        HAIKU: {"autoCompactWindow": 130_000}}});
    fs::write(c.ajustes(), antes.to_string()).unwrap();
    assert_eq!(c.rodar(&["modo", "on"], "").0, 0);
    assert_eq!(c.janela(), 200_000);
    let v: Value = serde_json::from_str(&fs::read_to_string(c.ajustes()).unwrap()).unwrap();
    assert_eq!(v["env"]["X"], "1");
    assert_eq!(v["modelSettings"][OPUS]["effortLevel"], "low");
    // O limite gravado por uma versão anterior, em outro modelo, continua lá.
    assert_eq!(v["modelSettings"][HAIKU]["autoCompactWindow"], 130_000);
    // A escolha da pessoa não é desfeita ao religar.
    assert_eq!(c.rodar(&["modo", "compactar", "auto"], "").0, 0);
    c.rodar(&["modo", "on"], "");
    assert_eq!(c.janela(), "auto");
    c.rodar(&["modo", "compactar", "300k"], "");
    assert_eq!(c.janela(), 300_000);
    assert_eq!(c.rodar(&["modo", "compactar", "50k"], "").0, 1);
    assert_eq!(c.janela(), 300_000);
}

/// Limite geral ou em outra forma do nome do modelo também é escolha da pessoa.
#[test]
fn ligar_respeita_limite_geral_e_variantes_do_modelo() {
    for antes in [
        json!({"autoCompactWindow": 700_000}),
        json!({"modelSettings": {"claude-opus-5-6[1m]": {"autoCompactWindow": 800_000}}}),
        json!({"modelSettings": {"claude-opus-5-6-20261101": {"autoCompactWindow": 800_000}}}),
        json!({"modelSettings": {"opus": {"autoCompactWindow": "auto"}}}),
    ] {
        let c = Casa::novo();
        fs::write(c.ajustes(), antes.to_string()).unwrap();
        assert_eq!(c.rodar(&["modo", "on"], "").0, 0);
        let v: Value = serde_json::from_str(&fs::read_to_string(c.ajustes()).unwrap()).unwrap();
        assert_eq!(v["modelSettings"], antes["modelSettings"]);
        let geral = &antes["autoCompactWindow"];
        let esperado = if geral.is_null() {
            &json!(200_000)
        } else {
            geral
        };
        assert_eq!(&v["autoCompactWindow"], esperado);
        // O pedido explícito continua gravando.
        assert_eq!(c.rodar(&["modo", "compactar", "300k"], "").0, 0);
        assert_eq!(c.janela(), 300_000, "{antes}");
    }
    // Variante sem limite, ou de outro modelo, não é escolha.
    let c = Casa::novo();
    let antes = json!({"modelSettings": {"claude-opus-5-6[1m]": {"effortLevel": "low"},
        "sonnet": {"autoCompactWindow": 800_000}}});
    fs::write(c.ajustes(), antes.to_string()).unwrap();
    c.rodar(&["modo", "on"], "");
    assert_eq!(c.janela(), 200_000);
}

#[test]
fn ligar_aplica_os_limites_gerais_sem_trocar_os_da_pessoa() {
    let c = Casa::novo();
    fs::write(c.ajustes(), r#"{"bashOutputMaxChars": 50000}"#).unwrap();
    c.rodar(&["modo", "on"], "");
    let v: Value = serde_json::from_str(&fs::read_to_string(c.ajustes()).unwrap()).unwrap();
    assert_eq!(v["autoCompactWindow"], 200_000);
    assert_eq!(v["bashOutputMaxChars"], 50_000);
}

#[test]
fn instalar_grava_os_limites_gerais() {
    let c = Casa::novo();
    let projeto = c.projeto().display().to_string();
    let (codigo, saida) = c.rodar(&["instalar", "--projeto", &projeto], "");
    assert_eq!(codigo, 0, "{saida}");
    let v: Value = serde_json::from_str(&fs::read_to_string(c.ajustes()).unwrap()).unwrap();
    assert_eq!(v["autoCompactWindow"], 200_000);
    assert_eq!(v["bashOutputMaxChars"], 12_000);
}

/// O limite geral que o próprio roteador grava não pode passar por escolha da pessoa.
#[test]
fn limite_do_modelo_vale_junto_com_o_geral() {
    let projeto = |c: &Casa| c.projeto().display().to_string();
    for instalar_antes in [false, true] {
        let c = Casa::novo();
        let cfg = c.projeto().join(".claude/roteador/config.json");
        let mut v: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
        v["economia"]["compactar_em"] = json!(300_000);
        fs::write(&cfg, v.to_string()).unwrap();
        if instalar_antes {
            assert_eq!(c.rodar(&["instalar", "--projeto", &projeto(&c)], "").0, 0);
        }
        // Religar não muda nada.
        for _ in 0..2 {
            assert_eq!(c.rodar(&["modo", "on"], "").0, 0);
            let v: Value = serde_json::from_str(&fs::read_to_string(c.ajustes()).unwrap()).unwrap();
            assert_eq!(c.janela(), 300_000, "instalar antes: {instalar_antes}");
            assert_eq!(v["autoCompactWindow"], 200_000);
        }
    }
}

#[test]
fn ajustes_ilegiveis_ficam_intactos() {
    let c = Casa::novo();
    fs::write(c.ajustes(), "{ quebrado").unwrap();
    assert_eq!(c.rodar(&["modo", "compactar", "130k"], "").0, 1);
    assert_eq!(c.rodar(&["modo", "on"], "").0, 0);
    assert_eq!(fs::read_to_string(c.ajustes()).unwrap(), "{ quebrado");
}

#[test]
fn pergunta_simples_e_respondida_na_sessao_pequena() {
    let c = Casa::novo();
    c.rodar(&["modo", "on"], "");
    let direto = |t: &str| t.contains("responda você mesmo") && !t.contains("Se delegar, use");
    // Do modelo do nível para cima, até o teto.
    for (modelo, tokens) in [
        (HAIKU, 60_000),
        ("claude-sonnet-5-6", 60_000),
        (OPUS, 60_000),
        (OPUS, 200_000),
    ] {
        let t = c.mensagem(modelo, tokens, "simples", 0.9);
        assert!(direto(&t), "{modelo} {tokens}: {t}");
    }
    // Sessão grande, modelo desconhecido, nível maior ou entrega de código: a decisão traz o delegado.
    for (modelo, tokens, nivel, texto) in [
        (OPUS, 200_001, "simples", 0.9),
        ("outro-modelo", 60_000, "simples", 0.9),
        (OPUS, 60_000, "dificil", 0.9),
        (OPUS, 60_000, "simples", 0.1),
    ] {
        let t = c.mensagem(modelo, tokens, nivel, texto);
        assert!(
            t.contains("Se delegar, use") && t.contains("`model: ") && !direto(&t),
            "{t}"
        );
    }
    assert_eq!(c.rodar(&["modo", "direto", "off"], "").0, 0);
    assert!(!direto(&c.mensagem(HAIKU, 60_000, "simples", 0.9)));
    assert_eq!(c.rodar(&["modo", "direto", "80"], "").0, 1);
    assert_eq!(c.rodar(&["modo", "on", "80k"], "").0, 2);
    let (_, saida) = c.rodar(&["modo", "direto", "80k"], "");
    assert!(saida.contains("80000"), "{saida}");
    let (_, saida) = c.rodar(&["modo", "direto", "on"], "");
    assert!(saida.contains("200000"), "{saida}");
    assert!(direto(&c.mensagem(HAIKU, 60_000, "simples", 0.9)));
}

#[test]
fn ligar_indica_o_modelo_da_configuracao() {
    let c = Casa::novo();
    let (_, saida) = c.rodar(&["modo", "on"], "");
    assert!(saida.contains("/model claude-opus-5-6"), "{saida}");
    // Quem já tem a configuração antiga continua com a escolha dela.
    let cfg = c.projeto().join(".claude/roteador/config.json");
    let mut v: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
    v["economia"]["modelo_coordenador"] = json!(HAIKU);
    fs::write(&cfg, v.to_string()).unwrap();
    let (_, saida) = c.rodar(&["modo", "on"], "");
    assert!(saida.contains("/model claude-haiku-5-5"), "{saida}");
}

#[test]
fn sombra_registra_a_resposta_direta_como_o_modo_on() {
    for (tokens, esperado) in [(60_000, json!(true)), (250_000, Value::Null)] {
        for modo in ["on", "sombra"] {
            let c = Casa::novo();
            assert_eq!(c.rodar(&["modo", modo], "").0, 0);
            let saida = c.enviar(HAIKU, tokens, "simples", 0.9);
            assert_eq!(saida.trim().is_empty(), modo == "sombra", "{modo}: {saida}");
            let d = c.ultima_linha("decisoes.jsonl");
            assert_eq!(d["modo"], modo);
            assert_eq!(d["execucao_direta"], esperado, "{modo} {tokens}: {d}");
        }
    }
}

#[test]
fn resumo_preserva_as_tarefas_da_sessao() {
    let c = Casa::novo();
    c.rodar(&["modo", "on"], "");
    c.mensagem(HAIKU, 150_000, "dificil", 0.1);
    let evento = |sid: &str, extra: Value| {
        let mut e = json!({"hook_event_name": "PreCompact", "session_id": sid, "trigger": "auto"});
        e.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        c.rodar(&["hook"], &e.to_string())
    };
    let (codigo, texto) = evento("s", json!({}));
    assert_eq!(codigo, 0);
    assert!(
        texto.contains("- T-") && texto.contains("o que significa esse erro?"),
        "{texto}"
    );
    assert!(!evento("outra", json!({})).1.contains("- T-"));
    assert_eq!(evento("s", json!({"agent_id": "a1"})).1, "");
    c.rodar(&["modo", "off"], "");
    assert_eq!(evento("s", json!({})).1, "");
}

#[test]
fn compactar_pelo_jev_com_controle() {
    let c = Casa::novo();
    let saida = "linha de código ".repeat(9000);
    let mut m = vec![json!({"role": "user", "text": "conserte", "toolUses": [], "handle": "h"})];
    for i in 0..5 {
        m.push(json!({"role": "assistant", "text": "", "toolUses":
            [{"tool_use_id": format!("r{i}"), "tool": "Read", "input": {"p": i}, "text": saida}]}));
        m.push(
            json!({"role": "user", "text": "", "toolUses": [], "toolResults":
            [{"tool_use_id": format!("r{i}"), "text": saida, "isError": false}]}),
        );
    }
    for _ in 0..6 {
        m.push(json!({"role": "assistant", "text": "fim", "toolUses": []}));
    }
    let respostas: serde_json::Map<String, Value> = (1..=5)
        .flat_map(|i| [format!("call_t{i}"), format!("result_t{i}")])
        .map(|k| (k, json!({"noul": 0.1})))
        .collect();
    fs::write(
        c.0 .0.join("respostas.json"),
        json!({"respostas": respostas}).to_string(),
    )
    .unwrap();
    let evento = json!({"trigger": "auto", "messages": m}).to_string();
    let rodar = || -> Value {
        let (codigo, saida) = c.rodar(&["compactar"], &evento);
        assert_eq!(codigo, 0);
        serde_json::from_str(&saida).unwrap()
    };
    // Sobram o pedido e as 6 mensagens mais novas, devolvidos pelo índice.
    assert_eq!(rodar()["mensagens"], json!([0, 11, 12, 13, 14, 15, 16]));
    let log = fs::read_to_string(c.projeto().join(".claude/roteador/compactacoes.jsonl")).unwrap();
    assert!(
        log.contains("\"gatilho\":\"auto\"") || log.contains("\"gatilho\": \"auto\""),
        "{log}"
    );

    // Sombra: a conversa não muda, e o registro diz o que o `on` faria.
    let no_on = c.ultima_linha("compactacoes.jsonl");
    assert_eq!(c.rodar(&["modo", "sombra"], "").0, 0);
    assert_eq!(rodar(), json!({"motivo": "sombra"}));
    let na_sombra = c.ultima_linha("compactacoes.jsonl");
    assert_eq!(na_sombra["modo"], "sombra");
    assert_eq!(na_sombra["motivo_do_resumo"], "sombra");
    for chave in ["tokens_antes", "tokens_depois", "chamadas_removidas"] {
        assert!(na_sombra[chave].is_u64(), "{na_sombra}");
        assert_eq!(na_sombra[chave], no_on[chave], "{chave}");
    }
    c.rodar(&["modo", "on"], "");

    c.rodar(&["modo", "direto", "80k"], "");
    assert_eq!(c.rodar(&["modo", "compactador", "claude"], "").0, 0);
    assert_eq!(rodar(), json!({"motivo": "desligado"}));
    // Uma escolha não apaga a outra.
    assert!(c.rodar(&["modo"], "").1.contains("80000"));
    assert_eq!(c.rodar(&["modo", "compactador", "x"], "").0, 1);
    c.rodar(&["modo", "compactador", "jev"], "");
    assert!(rodar()["mensagens"].is_array());
    // Configuração quebrada: nada sai da máquina.
    let cfg = c.projeto().join(".claude/roteador/config.json");
    let boa = fs::read_to_string(&cfg).unwrap();
    fs::write(&cfg, "{ quebrada").unwrap();
    assert_eq!(rodar(), json!({"motivo": "configuracao_invalida"}));
    fs::write(&cfg, boa).unwrap();
    let (codigo, saida) = c.rodar(&["compactar"], "lixo");
    assert_eq!((codigo, saida.contains("motivo")), (0, true));
}

/// `config.json` antigo com limite geral já gravado: o `on` diz que o valor não foi aplicado.
#[test]
fn ligar_avisa_quando_o_limite_da_configuracao_nao_entra() {
    let c = Casa::novo();
    let cfg = c.projeto().join(".claude/roteador/config.json");
    let mut v: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
    v["economia"]["modelo_coordenador"] = json!("claude-haiku-5-5");
    v["economia"]["compactar_em"] = json!(130_000);
    fs::write(&cfg, v.to_string()).unwrap();
    fs::write(c.ajustes(), r#"{"autoCompactWindow": 200000}"#).unwrap();
    let (codigo, saida) = c.rodar(&["modo", "on"], "");
    assert_eq!(codigo, 0);
    assert!(
        saida.contains("compactar_em (130000) não foi aplicado"),
        "{saida}"
    );
    assert!(saida.contains("compactar 130000"), "{saida}");
    // Gravado o valor pedido, não há o que avisar.
    c.rodar(&["modo", "compactar", "130000"], "");
    let saida = c.rodar(&["modo", "on"], "").1;
    assert!(!saida.contains("não foi aplicado"), "{saida}");
}
