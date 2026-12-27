//! Modo sombra, reserva por palavras, pausa pela cota, sessão nova e comandos de consulta.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod apoio;

use apoio::Projeto;
use roteador_nucleo::tempo::escrever_iso;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;

const RELATORIO: &str =
    "## Objetivo\na\n## O que foi feito\nb\n## Resultado\nc\n## Pendências\nfalta o teste\n";

fn agora() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn skill(p: &Projeto, nome: &str, descricao: &str) {
    let pasta = p.base().join("usuario/skills").join(nome);
    fs::create_dir_all(&pasta).unwrap();
    fs::write(
        pasta.join("SKILL.md"),
        format!("---\nname: {nome}\ndescription: {descricao}\n---\ncorpo\n"),
    )
    .unwrap();
}

fn respostas(tarefa: Value) -> Value {
    json!({
        "nivel": {"choice": "rotina", "confidence": 0.99},
        "especialista": {"choice": "general-purpose", "confidence": 0.9},
        "tarefa": tarefa,
        "risco": {"noul": 0.0}})
}

fn iniciar(p: &Projeto) {
    p.responder(respostas(Value::Null));
    p.mensagem("cria o endpoint de exportação de pedidos");
}

/// Transcrição com uma resposta da sessão `s1`, no lugar em que o Claude Code grava.
fn transcricao(p: &Projeto, tokens: u64, skill: Option<&str>) -> PathBuf {
    // Caminho real: no Windows, a pasta temporária pode vir com o nome curto (`RUNNER~1`).
    let real = p.raiz().canonicalize().unwrap();
    let raiz: String = real
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let pasta = p.base().join("usuario/projects").join(raiz);
    fs::create_dir_all(&pasta).unwrap();
    let conteudo = skill.map_or_else(
        || json!([]),
        |s| json!([{"type": "tool_use", "name": "Skill", "input": {"skill": s}}]),
    );
    let linha = json!({
        "type": "assistant", "sessionId": "s1", "cwd": p.raiz(),
        "timestamp": escrever_iso(agora() + 1),
        "message": {"id": "m1", "model": "claude-opus-5-6", "content": conteudo,
            "usage": {"input_tokens": tokens, "output_tokens": 1000}}});
    let arq = pasta.join("s1.jsonl");
    fs::write(&arq, format!("{linha}\n")).unwrap();
    arq
}

fn cota(p: &Projeto, usado: f64, reset: i64) {
    let e = json!({"session_id": "s1", "rate_limits": {
        "five_hour": {"used_percentage": usado, "resets_at": reset}}});
    assert_eq!(p.rodar(&["status-linha"], &e.to_string()).0, 0);
}

fn salvar_ponto(p: &Projeto) {
    let id = p.tarefa();
    let args = ["relatorio", "salvar", "--tarefa", &id, "--tipo", "correcao"];
    let args = [&args[..], &["--situacao", "parcial"]].concat();
    let (codigo, _, erro) = p.rodar(&args, RELATORIO);
    assert_eq!(codigo, 0, "{erro}");
}

fn sessao(p: &Projeto) -> Value {
    let arq = p.base().join("continuidade/estado.json");
    let v: Value = serde_json::from_str(&fs::read_to_string(arq).unwrap()).unwrap();
    v["sessoes"]["s1"].clone()
}

fn ultima_decisao(p: &Projeto) -> Value {
    let texto = fs::read_to_string(p.estado().join("decisoes.jsonl")).unwrap();
    serde_json::from_str(texto.lines().last().unwrap()).unwrap()
}

#[test]
fn sombra_registra_a_decisao_e_nao_mostra_nada() {
    let p = Projeto::novo();
    assert_eq!(p.rodar(&["modo", "sombra"], "").0, 0);
    let inicio = p.evento("SessionStart", json!({"source": "startup"}));
    assert!(
        !inicio.to_string().contains("[regras do projeto"),
        "{inicio}"
    );
    p.responder(respostas(Value::Null));
    assert_eq!(p.mensagem("cria o endpoint de exportação de pedidos"), "");
    let d = ultima_decisao(&p);
    assert_eq!(d["modo"], "sombra");
    assert_eq!(d["injetado"], "sombra");
    assert_eq!(d["nivel_final"], "rotina");
    // O comando compara com o que a sessão usou.
    transcricao(&p, 10, None);
    let (codigo, saida, _) = p.rodar(&["avaliar", "--sombra"], "");
    assert_eq!(codigo, 0);
    assert!(saida.contains("1 mensagens comparadas"), "{saida}");
    assert!(saida.contains("nenhuma dos dois lados: 1"), "{saida}");
}

#[test]
fn sem_classificador_a_reserva_escolhe_pelas_palavras() {
    let p = Projeto::novo();
    skill(
        &p,
        "database-migration",
        "Cria migrações do banco Postgres com reversão",
    );
    skill(&p, "test-flutter", "Escreve testes de telas em Flutter");
    fs::write(p.base().join("respostas.json"), r#"{"falha": "timeout"}"#).unwrap();
    let texto = p.mensagem("escreva a migração do banco para a coluna de telefone");
    assert!(texto.contains("database-migration"), "{texto}");
    assert_eq!(ultima_decisao(&p)["skill_motivo"], "reserva");
    let p = Projeto::novo();
    skill(
        &p,
        "database-migration",
        "Cria migrações do banco Postgres com reversão",
    );
    p.config(|c| c["classificador"]["reserva"] = json!(false));
    fs::write(p.base().join("respostas.json"), r#"{"falha": "timeout"}"#).unwrap();
    let texto = p.mensagem("escreva a migração do banco para a coluna de endereço");
    assert!(!texto.contains("database-migration"), "{texto}");
}

#[test]
fn assunto_novo_em_conversa_grande_sugere_outra_sessao_uma_vez() {
    let p = Projeto::novo();
    iniciar(&p);
    let arq = transcricao(&p, 150_000, None);
    p.responder(respostas(json!({"choice": "nova", "confidence": 0.95})));
    let mandar = |texto: &str| {
        let v = p.evento(
            "UserPromptSubmit",
            json!({"prompt": texto, "transcript_path": arq}),
        );
        v.to_string().contains("[sessão] Assunto novo")
    };
    assert!(mandar("agora escreve o manual de instalação do aplicativo"));
    assert!(!mandar("e revisa as cores da tela de login do painel"));

    let p = Projeto::novo();
    iniciar(&p);
    let arq = transcricao(&p, 50_000, None);
    p.responder(respostas(json!({"choice": "nova", "confidence": 0.95})));
    let v = p.evento(
        "UserPromptSubmit",
        json!({"prompt": "agora escreve o manual de instalação", "transcript_path": arq}),
    );
    assert!(!v.to_string().contains("[sessão] Assunto novo"));
}

#[test]
fn cota_no_fim_pausa_com_o_ponto_salvo_e_agenda_a_retomada() {
    let p = Projeto::novo();
    iniciar(&p);
    let reset = agora() + 3600;
    cota(&p, 92.0, reset);
    let ferramenta = json!({"tool_name": "Agent", "tool_input": {}, "tool_response": {}});
    let v = p.evento("PostToolUse", ferramenta.clone()).to_string();
    assert!(v.contains("[cota]") && v.contains(&p.tarefa()), "{v}");
    assert!(v.contains("--situacao parcial"), "{v}");
    // Uma vez por janela.
    assert!(!p
        .evento("PostToolUse", ferramenta)
        .to_string()
        .contains("[cota]"));
    salvar_ponto(&p);
    p.evento("Stop", json!({}));
    let s = sessao(&p);
    assert_eq!(s["situacao"], "limite", "{s}");
    assert_eq!(s["limite"]["reset_em"], escrever_iso(reset));
    assert_eq!(s["limite"]["fonte_reset"], "cota");
    assert_eq!(s["limite"]["tarefa_id"], p.tarefa());

    // Sem o ponto salvo, parar é só parar.
    let p = Projeto::novo();
    iniciar(&p);
    cota(&p, 92.0, reset);
    assert!(p.mensagem("continua").contains("[cota]"));
    p.evento("Stop", json!({}));
    assert_eq!(sessao(&p)["situacao"], "concluida");
}

#[test]
fn cota_folgada_ou_usuario_que_segue_nao_pausam() {
    let p = Projeto::novo();
    iniciar(&p);
    cota(&p, 60.0, agora() + 3600);
    assert!(!p.mensagem("continua").contains("[cota]"));
    cota(&p, 95.0, agora() + 3600);
    assert!(p.mensagem("continua").contains("[cota]"));
    // O usuário mandou seguir depois do aviso.
    assert!(!p.mensagem("pode seguir").contains("[cota]"));
    salvar_ponto(&p);
    p.evento("Stop", json!({}));
    assert_ne!(sessao(&p)["situacao"], "limite");

    let p = Projeto::novo();
    fs::create_dir_all(p.base().join("continuidade")).unwrap();
    fs::write(
        p.base().join("continuidade/config.json"),
        r#"{"pausa_cota_pct": 0}"#,
    )
    .unwrap();
    iniciar(&p);
    cota(&p, 99.0, agora() + 3600);
    assert!(!p.mensagem("continua").contains("[cota]"));
}

/// Muda um arquivo JSON da continuidade.
fn mudar_continuidade(p: &Projeto, nome: &str, mudar: impl FnOnce(&mut Value)) {
    let arq = p.base().join("continuidade").join(nome);
    let mut v: Value = serde_json::from_str(&fs::read_to_string(&arq).unwrap()).unwrap();
    mudar(&mut v);
    fs::write(&arq, v.to_string()).unwrap();
}

#[test]
fn leitura_velha_da_cota_nao_avisa() {
    for (idade, avisa) in [(14 * 60, true), (16 * 60, false), (-120, false)] {
        let p = Projeto::novo();
        iniciar(&p);
        cota(&p, 95.0, agora() + 3600);
        mudar_continuidade(&p, "cota.json", |v| {
            v["em"] = json!(escrever_iso(agora() - idade));
        });
        assert_eq!(p.mensagem("continua").contains("[cota]"), avisa, "{idade}");
    }
}

#[test]
fn cota_no_fim_fica_em_silencio_na_sombra_e_na_retomada() {
    let p = Projeto::novo();
    iniciar(&p);
    cota(&p, 95.0, agora() + 3600);
    let ferramenta = json!({"tool_name": "Agent", "tool_input": {}, "tool_response": {}});
    for modo in ["sombra", "off"] {
        fs::write(p.estado().join("modo"), modo).unwrap();
        assert_eq!(p.mensagem("continua"), "", "{modo}");
        let v = p.evento("PostToolUse", ferramenta.clone()).to_string();
        assert!(!v.contains("[cota]"), "{modo}: {v}");
    }
    // O silêncio não gastou o aviso da janela.
    fs::write(p.estado().join("modo"), "on").unwrap();
    assert!(p.mensagem("continua").contains("[cota]"));

    let p = Projeto::novo().variavel("ROTEADOR_CONTINUIDADE_ORIGEM", "s0");
    iniciar(&p);
    cota(&p, 95.0, agora() + 3600);
    assert!(!p.mensagem("continua").contains("[cota]"));
}

#[test]
fn pausa_pela_cota_espera_o_subagente_terminar() {
    let p = Projeto::novo();
    iniciar(&p);
    cota(&p, 92.0, agora() + 3600);
    assert!(p.mensagem("continua").contains("[cota]"));
    salvar_ponto(&p);
    let rodando = json!({"background_tasks": [{"type": "subagent", "status": "running"}]});
    p.evento("Stop", rodando);
    assert_ne!(sessao(&p)["situacao"], "limite");
}

#[test]
fn ponto_anterior_ao_aviso_ou_janela_ja_reaberta_nao_pausam() {
    let p = Projeto::novo();
    iniciar(&p);
    salvar_ponto(&p);
    // As datas têm precisão de segundos.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    cota(&p, 92.0, agora() + 3600);
    // Pela ferramenta: uma mensagem nova poderia trocar a tarefa corrente, e o motivo seria outro.
    let tarefa = p.tarefa();
    let ferramenta = json!({"tool_name": "Agent", "tool_input": {}, "tool_response": {}});
    let v = p.evento("PostToolUse", ferramenta).to_string();
    assert!(v.contains("[cota]") && v.contains(&tarefa), "{v}");
    p.evento("Stop", json!({}));
    assert_eq!(p.tarefa(), tarefa);
    assert_eq!(sessao(&p)["situacao"], "concluida");
    // O mesmo ponto, regravado depois do aviso, pausa.
    salvar_ponto(&p);
    mudar_continuidade(&p, "estado.json", |v| {
        v["sessoes"]["s1"]["situacao"] = json!("em_andamento");
    });
    p.evento("Stop", json!({}));
    assert_eq!(sessao(&p)["situacao"], "limite");

    let p = Projeto::novo();
    iniciar(&p);
    cota(&p, 92.0, agora() + 3600);
    assert!(p.mensagem("continua").contains("[cota]"));
    salvar_ponto(&p);
    mudar_continuidade(&p, "estado.json", |v| {
        v["sessoes"]["s1"]["cota"]["reset_em"] = json!(escrever_iso(agora() - 1));
    });
    p.evento("Stop", json!({}));
    assert_eq!(sessao(&p)["situacao"], "concluida");
}

/// A retomada limpa compara o ponto salvo com a última mensagem, também a que não vira pedido.
#[test]
fn mensagem_curta_marca_a_hora_e_mantem_o_pedido() {
    let p = Projeto::novo();
    iniciar(&p);
    let pedido = sessao(&p)["pedido"].clone();
    mudar_continuidade(&p, "estado.json", |v| {
        v["sessoes"]["s1"]["mensagem_em"] = json!(escrever_iso(agora() - 600));
        v["sessoes"]["s1"]["pedido_em"] = json!(escrever_iso(agora() - 600));
    });
    let antes = sessao(&p);
    p.mensagem("nao mexa no banco");
    let depois = sessao(&p);
    assert_eq!(depois["pedido"], pedido);
    assert_eq!(depois["pedido_em"], antes["pedido_em"]);
    assert_ne!(depois["mensagem_em"], antes["mensagem_em"]);
}

/// Da mensagem ao verificador: a instrução dada depois do ponto só existe na conversa antiga.
#[test]
fn mensagem_curta_depois_do_ponto_impede_a_conversa_limpa() {
    for (mensagem, decisao) in [
        (None, "retomar (conversa limpa)"),
        (Some("nao mexa no banco"), "retomar (no lugar)"),
    ] {
        let p = Projeto::novo();
        fs::create_dir_all(p.base().join("continuidade")).unwrap();
        fs::write(
            p.base().join("continuidade/config.json"),
            r#"{"retomada_limpa_min": 0}"#,
        )
        .unwrap();
        iniciar(&p);
        let conversa = transcricao(&p, 200_000, None);
        cota(&p, 92.0, agora() + 3600);
        assert!(p.mensagem("continua").contains("[cota]"));
        // As datas têm precisão de segundos.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        salvar_ponto(&p);
        let tarefa = p.tarefa();
        p.evento("Stop", json!({"transcript_path": conversa}));
        assert_eq!(sessao(&p)["situacao"], "limite");
        if let Some(m) = mensagem {
            p.responder(respostas(json!({"choice": tarefa, "confidence": 0.95})));
            p.mensagem(m);
        }
        p.evento(
            "StopFailure",
            json!({"transcript_path": conversa, "error": "rate_limit"}),
        );
        // Mesma tarefa: o que muda a decisão é só a mensagem.
        assert_eq!(sessao(&p)["limite"]["tarefa_id"], tarefa);
        mudar_continuidade(&p, "estado.json", |v| {
            v["sessoes"]["s1"]["proxima_verificacao"] = json!(escrever_iso(agora() - 60));
        });
        let (codigo, saida, erro) = p.rodar(&["verificar", "--seco"], "");
        assert_eq!(codigo, 0, "{erro}");
        assert!(saida.contains(decisao), "{mensagem:?}: {saida}{erro}");
    }
}

#[test]
fn mapa_lista_declaracoes_com_as_linhas() {
    let p = Projeto::novo();
    let arq = p.raiz().join("a.py");
    fs::write(
        &arq,
        "class Pedido:\n    def total(self):\n        return 1\n",
    )
    .unwrap();
    let (codigo, saida, _) = p.rodar(&["mapa", arq.to_str().unwrap()], "");
    assert_eq!(codigo, 0);
    assert!(
        saida.contains("class Pedido") && saida.contains("def total"),
        "{saida}"
    );
    assert!(!saida.contains("return 1"));
    let txt = p.raiz().join("a.txt");
    fs::write(&txt, "x").unwrap();
    assert_eq!(p.rodar(&["mapa", txt.to_str().unwrap()], "").0, 1);
    assert_eq!(p.rodar(&["mapa", "nao-existe.py"], "").0, 1);
}

#[test]
fn gastos_soma_por_modelo_e_tarefa() {
    let p = Projeto::novo();
    assert!(p.rodar(&["gastos"], "").1.contains("nenhuma resposta"));
    iniciar(&p);
    transcricao(&p, 1_000_000, None);
    let (codigo, saida, _) = p.rodar(&["gastos"], "");
    assert_eq!(codigo, 0);
    // 1 milhão de entrada a US$ 4 e mil de saída a US$ 20 por milhão.
    assert!(
        saida.contains("claude-opus-5-6") && saida.contains("4.02"),
        "{saida}"
    );
    assert!(saida.contains(&p.tarefa()), "{saida}");
    let (_, saida, _) = p.rodar(&["gastos", "--json"], "");
    assert!(serde_json::from_str::<Value>(&saida).unwrap().is_object());
}

#[test]
fn porque_explica_a_skill_que_ficou_de_fora() {
    let p = Projeto::novo();
    skill(&p, "test-flutter", "Escreve testes de telas em Flutter");
    fs::write(p.base().join("respostas.json"), r#"{"falha": "timeout"}"#).unwrap();
    p.mensagem("resume a reunião de ontem com o cliente");
    let (codigo, saida, _) = p.rodar(&["porque", "test-flutter"], "");
    assert_eq!(codigo, 0);
    assert!(saida.contains("oferecida ao classificador"), "{saida}");
    assert!(saida.contains("o classificador não respondeu"), "{saida}");
    let (_, saida, _) = p.rodar(&["porque", "inexistente"], "");
    assert!(saida.contains("não está no catálogo"), "{saida}");
}

#[test]
fn enxugar_propoe_so_as_skills_sem_uso() {
    let p = Projeto::novo();
    skill(&p, "usada", "Faz uma coisa");
    skill(&p, "parada", "Faz outra coisa");
    transcricao(&p, 10, Some("usada"));
    let (codigo, saida, _) = p.rodar(&["catalogo", "enxugar"], "");
    assert_eq!(codigo, 0);
    let v: Value = serde_json::from_str(&saida).unwrap();
    assert_eq!(v, json!({"skillOverrides": {"parada": "name-only"}}));
    // Só propõe: nada é gravado.
    assert!(!p.raiz().join(".claude/settings.local.json").exists());
}
