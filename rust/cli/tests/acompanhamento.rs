//! Parada por limite, andamento e retomada chegam à sessão principal, sem mensagem do dono.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod apoio;

use apoio::Projeto;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

const AGENTE: &str = "a1b2c3";

/// Sessão `s1` viva (o processo é o do teste), com o gancho já registrado no estado.
struct Cena {
    p: Projeto,
}

impl Cena {
    fn nova() -> Self {
        let p = Projeto::novo();
        let c = Cena { p };
        let sessoes = c.p.base().join("usuario/sessions");
        fs::create_dir_all(&sessoes).unwrap();
        fs::write(
            sessoes.join("1.json"),
            json!({"pid": std::process::id(), "sessionId": "s1", "status": "busy",
                   "entrypoint": "sdk-cli", "cwd": c.p.raiz()})
            .to_string(),
        )
        .unwrap();
        fs::create_dir_all(c.p.base().join("continuidade")).unwrap();
        fs::write(
            c.p.base().join("continuidade/config.json"),
            json!({"claude_bin": c.p.base().join("nao-existe"), "retomada_destacada": false})
                .to_string(),
        )
        .unwrap();
        fs::write(c.transcript(), "").unwrap();
        c.evento("SessionStart", json!({"source": "startup"}));
        c.mudar(|s| {
            s["situacao"] = json!("concluida");
            s["pedido"] = json!("corrige o defeito do relatório");
        });
        c
    }

    fn transcript(&self) -> PathBuf {
        self.p.base().join("s1.jsonl")
    }

    fn evento(&self, nome: &str, mais: Value) -> (i32, String, String) {
        let mut e = json!({"hook_event_name": nome, "session_id": "s1", "cwd": self.p.raiz(),
                           "transcript_path": self.transcript()});
        for (k, v) in mais.as_object().unwrap() {
            e[k] = v.clone();
        }
        self.p.rodar(&["hook"], &e.to_string())
    }

    fn estado(&self) -> Value {
        let arq = self.p.base().join("continuidade/estado.json");
        serde_json::from_str(&fs::read_to_string(arq).unwrap()).unwrap()
    }

    fn mudar(&self, f: impl FnOnce(&mut Value)) {
        let mut v = self.estado();
        f(&mut v["sessoes"]["s1"]);
        let arq = self.p.base().join("continuidade/estado.json");
        fs::write(arq, v.to_string()).unwrap();
    }

    fn verificar(&self) -> String {
        self.p.rodar(&["verificar"], "").1
    }

    /// O que a sessão recebe quando o sinal dela muda; vazio se nada a acorda.
    fn acordar(&self) -> String {
        let sinal = self.p.base().join("continuidade/sinais/s1");
        if fs::remove_file(&sinal).is_err() {
            return String::new();
        }
        let (codigo, _, erro) = self.evento(
            "FileChanged",
            json!({"file_path": sinal, "event": "change"}),
        );
        assert_eq!(codigo, if erro.is_empty() { 0 } else { 2 });
        erro
    }

    fn subagente(&self, id: &str, linhas: &[Value], parado_ha: u64) {
        let pasta = self.p.base().join("s1/subagents");
        fs::create_dir_all(&pasta).unwrap();
        let texto: String = linhas.iter().map(|l| format!("{l}\n")).collect();
        let arq = pasta.join(format!("agent-{id}.jsonl"));
        fs::write(&arq, texto).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&arq)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(parado_ha))
            .unwrap();
        fs::write(
            pasta.join(format!("agent-{id}.meta.json")),
            json!({"agentType": "rust-implementador", "description": "corrigir"}).to_string(),
        )
        .unwrap();
    }

    /// Liga o subagente à chamada de `Agent` que o lançou.
    fn chamada_de(&self, id: &str, chamada: &str) {
        fs::write(
            self.p
                .base()
                .join(format!("s1/subagents/agent-{id}.meta.json")),
            json!({"agentType": "x", "toolUseId": chamada}).to_string(),
        )
        .unwrap();
    }

    /// Linha de conversa da sessão principal, escrita `ha` segundos atrás.
    fn falar(&self, ha: i64) {
        let linha = json!({"type": "assistant", "timestamp": iso(agora() - ha),
            "message": {"content": [{"type": "text", "text": "O limite reabriu; sigo."}]}});
        let mut texto = fs::read_to_string(self.transcript()).unwrap();
        texto += &format!("{linha}\n");
        fs::write(self.transcript(), texto).unwrap();
    }

    fn mandar(&self, para: &str) -> String {
        self.evento(
            "PreToolUse",
            json!({"tool_name": "SendMessage", "tool_input": {"to": para, "message": "siga"}}),
        )
        .1
    }

    fn worktree(&self) -> PathBuf {
        let w = self.p.base().join("wt");
        fs::create_dir_all(&w).unwrap();
        fs::write(w.join(".git"), "gitdir: x").unwrap();
        w
    }

    fn editando(&self) -> Value {
        json!({"type": "assistant", "message": {"content": [
            {"type": "text", "text": "Falta rodar os testes."},
            {"type": "tool_use", "name": "Edit",
             "input": {"file_path": self.worktree().join("a.rs")}}]}})
    }

    fn lancar(&self, prompt: &str) -> String {
        self.lancar_como("", prompt)
    }

    fn lancar_como(&self, chamada: &str, prompt: &str) -> String {
        self.evento(
            "PreToolUse",
            json!({"tool_name": "Agent", "tool_use_id": chamada,
                   "tool_input": {"subagent_type": "rust-implementador", "prompt": prompt}}),
        )
        .1
    }
}

fn limite(ha: i64) -> Value {
    let em = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
        - ha;
    json!({"type": "assistant", "isApiErrorMessage": true, "error": "rate_limit",
           "timestamp": iso(em), "message": {"content": [
               {"type": "text", "text": "You've hit your session limit"}]}})
}

/// Época em ISO UTC (algoritmo civil de Hinnant).
fn iso(t: i64) -> String {
    let z = t.div_euclid(86_400) + 719_468;
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let mes = if mp < 10 { mp + 3 } else { mp - 9 };
    let ano = yoe + z.div_euclid(146_097) * 400 + i64::from(mes <= 2);
    let s = t.rem_euclid(86_400);
    format!(
        "{ano:04}-{mes:02}-{:02}T{:02}:{:02}:{:02}+00:00",
        doy - (153 * mp + 2) / 5 + 1,
        s / 3600,
        s % 3600 / 60,
        s % 60
    )
}

#[test]
fn parada_por_limite_leva_o_estado_parcial_a_sessao_principal() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando(), limite(60)], 60);
    c.verificar();
    let texto = c.acordar();
    assert!(texto.contains("parado por limite"), "{texto}");
    assert!(texto.contains(AGENTE), "{texto}");
    assert!(texto.contains("Falta rodar os testes."), "{texto}");
    assert!(texto.contains("SendMessage"), "{texto}");
    c.evento("Stop", json!({}));
    // Uma vez só por parada.
    c.verificar();
    assert_eq!(c.acordar(), "");
}

#[test]
fn recado_volta_a_fila_quando_o_turno_falha() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando(), limite(60)], 60);
    c.verificar();
    assert!(!c.acordar().is_empty());
    c.evento("StopFailure", json!({"error": "invalid_request"}));
    c.verificar();
    assert!(c.acordar().contains("parado por limite"));
}

#[test]
fn andamento_sai_no_intervalo_enquanto_ha_subagente_trabalhando() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando()], 5);
    c.mudar(|s| s["pedido_em"] = json!(iso(agora() - 10 * 60)));
    c.verificar();
    assert_eq!(c.acordar(), "", "dez minutos depois do pedido é cedo");
    c.mudar(|s| s["pedido_em"] = json!(iso(agora() - 31 * 60)));
    c.verificar();
    let texto = c.acordar();
    for parte in [
        "Andamento",
        "tarefa",
        AGENTE,
        "último passo: Edit",
        "próximo:",
    ] {
        assert!(texto.contains(parte), "{parte}: {texto}");
    }
    c.evento("Stop", json!({}));
    c.verificar();
    assert_eq!(c.acordar(), "", "o intervalo recomeça no recado");
}

#[test]
fn subagente_calado_sem_entregar_e_avisado() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando()], 3 * 3600);
    c.verificar();
    assert!(c.acordar().contains("parou de dar sinal"));
}

#[test]
fn comando_mostra_os_subagentes_da_sessao() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando()], 5);
    let (codigo, saida, _) = c.p.rodar(&["subagentes"], "");
    assert_eq!(codigo, 0);
    assert!(
        saida.contains(AGENTE) && saida.contains("trabalhando"),
        "{saida}"
    );
}

/// O `transcript_path` do Remote Control é um espelho sem os metadados dos subagentes.
#[test]
fn remote_control_usa_a_pasta_completa_dos_subagentes() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando()], 5);
    let espelho = c.p.base().join("s1/remote-control");
    fs::create_dir_all(espelho.join("s1/subagents")).unwrap();
    fs::write(espelho.join("s1.jsonl"), "").unwrap();
    c.mudar(|s| s["transcript"] = json!(espelho.join("s1.jsonl")));
    let saida = c.p.rodar(&["subagentes"], "").1;
    assert!(
        saida.contains(AGENTE) && saida.contains("rust-implementador"),
        "{saida}"
    );
}

#[test]
fn sessao_viva_e_acordada_para_continuar_antes_do_fork() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando(), limite(900)], 900);
    c.evento("StopFailure", json!({"error": "rate_limit"}));
    c.mudar(|s| s["proxima_verificacao"] = json!(iso(agora() - 60)));
    let saida = c.verificar();
    assert!(saida.contains("acordar a sessão original"), "{saida}");
    let texto = c.acordar();
    assert!(texto.contains("corrige o defeito do relatório"), "{texto}");
    assert!(texto.contains(AGENTE), "{texto}");
    let s = c.estado()["sessoes"]["s1"].clone();
    assert_eq!(s["situacao"], "em_andamento");
    // A original assumiu: nada de fork depois.
    assert!(!c.verificar().contains("fork"));
}

#[test]
fn sem_resposta_o_fork_comeca_e_a_original_recebe_o_aviso_de_inicio() {
    let c = Cena::nova();
    c.evento("StopFailure", json!({"error": "rate_limit"}));
    c.mudar(|s| {
        s["proxima_verificacao"] = json!(iso(agora() - 60));
        s["limite"]["chamada_em"] = json!(iso(agora() - 900));
    });
    assert!(c.verificar().contains("retomar (fork)"));
    let recados = c.estado()["recados"].clone();
    assert!(
        recados[0]["texto"].as_str().unwrap().contains("iniciada"),
        "{recados}"
    );
    assert!(c.p.base().join("continuidade/sinais/s1").is_file());
    c.mudar(|s| s["situacao"] = json!("retomando"));
    assert!(c.acordar().contains("Início:"));
}

#[test]
fn fork_espera_quem_ja_trabalha_no_worktree() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando()], 5);
    c.subagente("parado", &[c.editando(), limite(60)], 60);
    c.evento("StopFailure", json!({"error": "rate_limit"}));
    c.mudar(|s| {
        s["proxima_verificacao"] = json!(iso(agora() - 60));
        s["limite"]["chamada_em"] = json!(iso(agora() - 900));
    });
    let saida = c.verificar();
    assert!(
        saida.contains("espera") && saida.contains(AGENTE),
        "{saida}"
    );
    assert_eq!(c.estado()["sessoes"]["s1"]["situacao"], "limite");
}

#[test]
fn segundo_agente_no_mesmo_worktree_e_recusado() {
    let c = Cena::nova();
    let w = c.worktree();
    let pedido = format!("Trabalhe em `{}`.", w.display());
    assert_eq!(c.lancar(&pedido), "", "worktree livre");
    // O primeiro ainda não tem transcrição: vale a reserva do lançamento.
    assert!(c.lancar(&pedido).contains("deny"));
    c.subagente(AGENTE, &[c.editando(), limite(60)], 60);
    let saida = c.lancar(&pedido);
    assert!(saida.contains("deny") && saida.contains(AGENTE), "{saida}");
}

#[test]
fn mensagem_nao_acorda_agente_em_worktree_ocupado() {
    let c = Cena::nova();
    c.subagente("parado", &[c.editando(), limite(60)], 60);
    assert_eq!(c.mandar("parado"), "");
    c.subagente(AGENTE, &[c.editando()], 5);
    assert!(c.mandar("parado").contains("deny"));
}

/// O que terminou só lendo não tem worktree na transcrição: vale o do lançamento.
#[test]
fn mensagem_nao_acorda_quem_so_leu_com_o_worktree_dele_ocupado() {
    let c = Cena::nova();
    let pedido = format!("Trabalhe em `{}`.", c.worktree().display());
    assert_eq!(c.lancar_como("toolu_1", &pedido), "");
    let lendo = json!({"type": "assistant", "message": {"content": [
        {"type": "tool_use", "name": "Read", "input": {"file_path": "/x"}}]}});
    let entrega = json!({"type": "assistant", "message": {"content": [
        {"type": "tool_use", "name": "SubagentHandback", "input": {}}]}});
    c.subagente("leitor", &[lendo, entrega], 5);
    c.chamada_de("leitor", "toolu_1");
    assert_eq!(c.mandar("leitor"), "", "worktree livre");
    c.subagente(AGENTE, &[c.editando()], 5);
    let saida = c.mandar("leitor");
    assert!(saida.contains("deny") && saida.contains(AGENTE), "{saida}");
}

/// Com a retomada em fork no ar, a original não recebe ordem de retomar nem consegue fazê-lo.
#[test]
fn com_o_fork_no_ar_a_original_nao_retoma_o_subagente() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando(), limite(900)], 900);
    em_retomada(&c, std::process::id());
    // Quem parou antes do fork é assunto dele: nada de recado mandando retomar aqui.
    c.verificar();
    assert_eq!(c.acordar(), "");
    let mut v = c.estado();
    v["recados"] = json!([{"em": iso(agora()), "destino": "s1", "assunto": "inicio",
        "texto": "Início: Não retome a mesma tarefa aqui.", "pasta": c.p.raiz(), "entregue_em": null}]);
    fs::write(c.p.base().join("continuidade/estado.json"), v.to_string()).unwrap();
    c.verificar();
    let texto = c.acordar();
    assert!(
        texto.contains(AGENTE) && texto.contains("não retome aqui"),
        "{texto}"
    );
    assert!(!texto.contains("PODE RETOMAR"), "{texto}");
    assert!(c.mandar(AGENTE).contains("retomada automática"));
    // Uma mensagem do dono muda a situação, mas o trabalhador continua no ar.
    c.evento("UserPromptSubmit", json!({"prompt": "e aí?"}));
    assert!(c.mandar(AGENTE).contains("retomada automática"));
    // Acabou o fork: a mensagem volta a passar.
    c.mudar(|s| s["retomada_pid"] = json!(pid_morto()));
    assert_eq!(c.mandar(AGENTE), "");
}

/// O fork abre o substituto no worktree do que parou por limite na original.
#[test]
fn fork_substitui_o_parado_da_original() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando(), limite(60)], 60);
    let mut v = c.estado();
    v["sessoes"]["f1"] = json!({"origem": "s1", "situacao": "retomando"});
    fs::write(c.p.base().join("continuidade/estado.json"), v.to_string()).unwrap();
    let lancar = || {
        c.evento(
            "PreToolUse",
            json!({"session_id": "f1", "tool_name": "Agent", "tool_use_id": "t",
                "transcript_path": c.p.base().join("f1.jsonl"),
                "tool_input": {"subagent_type": "x",
                    "prompt": format!("Trabalhe em {}", c.worktree().display())}}),
        )
        .1
    };
    assert_eq!(lancar(), "");
    // Trabalhando, continua dono do worktree.
    c.subagente(AGENTE, &[c.editando()], 5);
    assert!(lancar().contains("deny"));
}

#[test]
fn relatorio_da_retomada_chega_com_subagente_em_segundo_plano() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando()], 5);
    let mut v = c.estado();
    v["sessoes"]["s1"]["pedido_em"] = json!(iso(agora()));
    v["relatorios"] = json!([{"id": "r1", "em": iso(agora()), "destino": "s1", "nome": null,
        "cwd": c.p.raiz(), "fork": "f", "texto": "entrega do fork", "entregue_em": null}]);
    fs::write(c.p.base().join("continuidade/estado.json"), v.to_string()).unwrap();
    c.verificar();
    assert!(c.acordar().contains("entrega do fork"));
}

/// Retomada em fork em curso, com o trabalhador `pid`.
fn em_retomada(c: &Cena, pid: u32) {
    c.evento("StopFailure", json!({"error": "rate_limit"}));
    c.mudar(|s| {
        s["situacao"] = json!("retomando");
        s["retomada_fork"] = json!(true);
        s["retomada_pid"] = json!(pid);
        s["retomada_iniciada_em"] = json!(iso(agora() - 120));
        s["limite"]["chamada_em"] = json!(iso(agora() - 900));
    });
}

/// PID que nenhum processo tem: passa do máximo do Linux e, por ser ímpar, não existe no Windows.
/// O de um processo encerrado não serve: o Windows o reaproveita logo, e o teste falha às vezes.
fn pid_morto() -> u32 {
    i32::MAX as u32
}

#[test]
fn turno_do_aviso_nao_conclui_a_retomada_em_fork() {
    for (evento, dados) in [
        ("Stop", json!({})),
        ("StopFailure", json!({"error": "rate_limit"})),
        ("StopFailure", json!({"error": "invalid_request"})),
    ] {
        let c = Cena::nova();
        em_retomada(&c, std::process::id());
        c.evento(evento, dados);
        assert_eq!(c.estado()["sessoes"]["s1"]["situacao"], "retomando");
        // Com o trabalhador vivo, nada é relançado; morto, a retomada sai de novo.
        assert!(!c.verificar().contains("retomar"));
        c.mudar(|s| s["retomada_pid"] = json!(pid_morto()));
        assert!(c.verificar().contains("retomar (fork)"), "{evento}");
    }
}

/// Citar um worktree ocupado basta para a recusa; só a linha `somente leitura:` a dispensa.
#[test]
fn worktree_ocupado_citado_e_recusado_salvo_somente_leitura() {
    let c = Cena::nova();
    let w = c.worktree().display().to_string();
    c.subagente(AGENTE, &[c.editando()], 5);
    for pedido in [
        format!("Trabalhe em {w}. Não edite a produção."),
        format!("Corrija o defeito. Não edite nada fora de {w}."),
        format!("Não crie outro worktree, o seu é {w}"),
        format!("Fix the bug. Do not edit anything outside {w}"),
        format!("Não pare até editar {w}/a.rs"),
        format!("worktree: {w}\nNunca faça merge."),
        format!("Não faça merge.\n- [{w}]"),
        format!("Não mexa em `{w}`."),
        format!("Isto não é somente leitura: trabalhe em {w}"),
        format!("somente leitura: /outro\nTrabalhe em {w}"),
    ] {
        let saida = c.lancar(&pedido);
        assert!(saida.contains("deny"), "{pedido}");
        assert!(saida.contains("somente leitura: "), "{saida}");
    }
    for pedido in [
        format!("Corrija o README. Não mexa em `{w}`.\nsomente leitura: {w}"),
        format!("Revise {w}/a.rs.\n- Somente leitura: `{w}`."),
        "Corrija o README.".to_string(),
    ] {
        assert_eq!(c.lancar(&pedido), "", "{pedido}");
    }
    assert!(c.estado()["reservas_worktree"]
        .as_array()
        .is_none_or(Vec::is_empty));
}

/// Pedido que cita dois worktrees: o outro fica livre quando se sabe em qual o agente trabalha.
#[test]
fn reserva_do_worktree_so_citado_cai_quando_o_agente_trabalha_em_outro() {
    let c = Cena::nova();
    let w = c.worktree();
    let outro = c.p.base().join("wt2");
    fs::create_dir_all(&outro).unwrap();
    fs::write(outro.join(".git"), "gitdir: y").unwrap();
    let pedido = format!(
        "Trabalhe em {}; {} é de outro.",
        w.display(),
        outro.display()
    );
    assert_eq!(c.lancar_como("toolu_1", &pedido), "");
    c.subagente(AGENTE, &[c.editando()], 5);
    c.chamada_de(AGENTE, "toolu_1");
    assert!(c.lancar(&format!("em {}", w.display())).contains("deny"));
    assert_eq!(c.lancar(&format!("em {}", outro.display())), "");
}

#[test]
fn reserva_dura_enquanto_o_agente_que_so_leu_esta_vivo() {
    let c = Cena::nova();
    let pedido = format!("Trabalhe em `{}`.", c.worktree().display());
    assert_eq!(c.lancar_como("toolu_1", &pedido), "");
    let lendo = json!({"type": "assistant", "message": {"content": [
        {"type": "tool_use", "name": "Read", "input": {"file_path": "/x"}}]}});
    let envelhecer = || {
        let arq = c.p.base().join("continuidade/estado.json");
        let mut v = c.estado();
        for r in v["reservas_worktree"].as_array_mut().unwrap() {
            r["em"] = json!(iso(agora() - 600));
        }
        fs::write(arq, v.to_string()).unwrap();
    };
    let gravar = |linhas: &[Value]| {
        c.subagente(AGENTE, linhas, 5);
        c.chamada_de(AGENTE, "toolu_1");
    };
    gravar(std::slice::from_ref(&lendo));
    envelhecer();
    let saida = c.lancar_como("toolu_2", &pedido);
    assert!(saida.contains("deny") && saida.contains(AGENTE), "{saida}");
    // Terminou: o worktree fica livre.
    let entrega = json!({"type": "assistant", "message": {"content": [
        {"type": "tool_use", "name": "SubagentHandback", "input": {}}]}});
    gravar(&[lendo, entrega]);
    assert_eq!(c.lancar_como("toolu_3", &pedido), "");
}

#[test]
fn recado_de_subagente_que_ja_terminou_nao_sai() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando(), limite(60)], 60);
    c.verificar();
    let entrega = json!({"type": "assistant", "message": {"content": [
        {"type": "tool_use", "name": "SubagentHandback", "input": {}}]}});
    c.subagente(AGENTE, &[c.editando(), limite(60), entrega], 5);
    assert_eq!(c.acordar(), "");
    c.verificar();
    assert_eq!(c.acordar(), "");
}

#[test]
fn pedido_de_continuacao_so_cita_quem_segue_parado() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando(), limite(900)], 900);
    c.evento("StopFailure", json!({"error": "rate_limit"}));
    c.mudar(|s| s["proxima_verificacao"] = json!(iso(agora() - 60)));
    c.verificar();
    let entrega = json!({"type": "assistant", "message": {"content": [
        {"type": "tool_use", "name": "SubagentHandback", "input": {}}]}});
    c.subagente(AGENTE, &[c.editando(), entrega], 5);
    let texto = c.acordar();
    assert!(texto.contains("O limite de uso reabriu"), "{texto}");
    assert!(!texto.contains(AGENTE), "{texto}");
}

#[test]
fn sessao_que_morre_na_continuacao_volta_a_ser_retomada() {
    let c = Cena::nova();
    c.evento("StopFailure", json!({"error": "rate_limit"}));
    c.mudar(|s| s["proxima_verificacao"] = json!(iso(agora() - 60)));
    c.verificar();
    assert!(c.acordar().contains("O limite de uso reabriu"));
    assert!(
        !c.verificar().contains("retomar"),
        "a sessão está trabalhando"
    );
    fs::remove_file(c.p.base().join("usuario/sessions/1.json")).unwrap();
    assert!(c.verificar().contains("retomar (no lugar)"));
}

/// A sessão falou sobre o recado, mais de dois minutos depois do limite, e morreu: isso não é
/// alguém ter continuado.
#[test]
fn fala_do_recado_nao_conta_como_continuacao() {
    // Morre no meio da continuação.
    let c = Cena::nova();
    c.evento("StopFailure", json!({"error": "rate_limit"}));
    c.mudar(|s| {
        s["proxima_verificacao"] = json!(iso(agora() - 60));
        s["limite"]["detectado_em"] = json!(iso(agora() - 900));
    });
    c.verificar();
    assert!(c.acordar().contains("O limite de uso reabriu"));
    c.falar(0);
    fs::remove_file(c.p.base().join("usuario/sessions/1.json")).unwrap();
    let saida = c.verificar();
    assert!(saida.contains("retomar (no lugar)"), "{saida}");

    // O trabalhador do fork morre depois do aviso de início.
    let c = Cena::nova();
    c.evento("StopFailure", json!({"error": "rate_limit"}));
    c.mudar(|s| {
        s["proxima_verificacao"] = json!(iso(agora() - 60));
        s["limite"]["detectado_em"] = json!(iso(agora() - 900));
        s["limite"]["chamada_em"] = json!(iso(agora() - 700));
    });
    assert!(c.verificar().contains("retomar (fork)"));
    c.mudar(|s| {
        s["situacao"] = json!("retomando");
        s["retomada_pid"] = json!(pid_morto());
        s["retomada_iniciada_em"] = json!(iso(agora() - 120));
    });
    assert!(c.acordar().contains("Início:"));
    c.falar(0);
    c.evento("Stop", json!({}));
    let saida = c.verificar();
    assert!(saida.contains("retomar (fork)"), "{saida}");
}

/// Conversa fora dos turnos do roteador continua valendo como continuação do dono.
#[test]
fn conversa_do_dono_depois_do_recado_conta_como_continuacao() {
    let c = Cena::nova();
    c.evento("StopFailure", json!({"error": "rate_limit"}));
    c.mudar(|s| {
        s["proxima_verificacao"] = json!(iso(agora() - 60));
        s["limite"]["detectado_em"] = json!(iso(agora() - 900));
        s["limite"]["chamada_em"] = json!(iso(agora() - 700));
        s["turnos_de_recado"] = json!([{"de": iso(agora() - 600), "ate": iso(agora() - 500)}]);
    });
    c.falar(550);
    assert!(c
        .p
        .rodar(&["verificar", "--seco"], "")
        .1
        .contains("retomar (fork)"));
    c.falar(300);
    assert!(c.verificar().contains("já continuada"));
}

#[test]
fn continuacao_terminada_nao_e_refeita() {
    let c = Cena::nova();
    c.evento("StopFailure", json!({"error": "rate_limit"}));
    c.mudar(|s| s["proxima_verificacao"] = json!(iso(agora() - 60)));
    c.verificar();
    assert!(!c.acordar().is_empty());
    c.evento("Stop", json!({}));
    fs::remove_file(c.p.base().join("usuario/sessions/1.json")).unwrap();
    assert!(!c.verificar().contains("retomar"));
}

#[test]
fn recados_respeitam_o_teto_de_despertares_por_hora() {
    let c = Cena::nova();
    let mut acordou = 0;
    for i in 0..6 {
        c.subagente(&format!("ag{i}"), &[c.editando(), limite(60)], 60);
        c.verificar();
        acordou += usize::from(!c.acordar().is_empty());
        c.evento("Stop", json!({}));
    }
    assert_eq!(acordou, 4);
    // O que ficou na fila sai quando a hora vira.
    c.mudar(|s| s["despertares"] = json!([]));
    c.verificar();
    let texto = c.acordar();
    assert!(texto.contains("ag4") && texto.contains("ag5"), "{texto}");
}

fn agora() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

/// Chamada recusada não abre subagente: não entra na contagem. No modo `sombra`, nada é recusado.
#[test]
fn recusa_nao_conta_como_subagente_aberto_e_sombra_nao_recusa() {
    let c = Cena::nova();
    let pedido = format!("Trabalhe em {}.", c.worktree().display());
    c.subagente(AGENTE, &[c.editando()], 5);
    for _ in 0..30 {
        let saida = c.lancar(&pedido);
        assert!(saida.contains("deny"), "{saida}");
        assert!(!saida.contains("subagentes"), "{saida}");
    }
    assert_eq!(c.p.rodar(&["modo", "sombra"], "").0, 0);
    assert_eq!(c.lancar(&pedido), "");
}

/// Tarefa com o subagente lançado e sem fim registrado; ele parou com `ultima`.
fn tarefa_com_subagente(c: &Cena, ultima: Value) {
    c.p.responder(json!({
        "nivel": {"choice": "rotina", "confidence": 0.99},
        "especialista": {"choice": "general-purpose", "confidence": 0.9},
        "risco": {"noul": 0.0}}));
    c.evento(
        "UserPromptSubmit",
        json!({"prompt": "cria o endpoint de exportação de pedidos"}),
    );
    let pedido = json!({"subagent_type": "general-purpose", "model": "sonnet"});
    for (nome, resposta) in [
        ("PreToolUse", json!(null)),
        (
            "PostToolUse",
            json!({"agentId": AGENTE, "status": "async_launched"}),
        ),
    ] {
        c.evento(
            nome,
            json!({"tool_name": "Agent", "tool_use_id": "u1", "tool_input": pedido,
                   "tool_response": resposta}),
        );
    }
    c.subagente(AGENTE, &[c.editando(), ultima], 900);
}

/// Mensagem do dono sobre a tarefa: o contexto que a sessão recebe.
fn perguntar(c: &Cena, nivel: &str) -> String {
    c.p.responder(json!({
        "nivel": {"choice": nivel, "confidence": 0.99},
        "especialista": {"choice": "general-purpose", "confidence": 0.9},
        "risco": {"noul": 0.0}, "entregavel_texto": {"noul": 0.9}}));
    let fala = json!({"type": "assistant", "message": {"model": "claude-opus-5-6",
        "usage": {"input_tokens": 60_000}}});
    fs::write(c.transcript(), format!("{fala}\n")).unwrap();
    let pergunta = format!("@{} o que falta nisso?", c.p.tarefa());
    let saida = c.evento("UserPromptSubmit", json!({"prompt": pergunta})).1;
    let v: Value = serde_json::from_str(&saida).unwrap();
    let texto = v["hookSpecificOutput"]["additionalContext"].as_str();
    texto.unwrap().to_string()
}

/// O aviso não manda usar o SendMessage que a continuidade recusa.
#[test]
fn com_o_fork_no_ar_a_decisao_manda_esperar_o_relatorio() {
    let c = Cena::nova();
    tarefa_com_subagente(&c, limite(900));
    em_retomada(&c, std::process::id());
    for (nivel, direta) in [("simples", true), ("rotina", false)] {
        let texto = perguntar(&c, nivel);
        assert_eq!(texto.contains("responda você mesmo"), direta, "{texto}");
        assert!(texto.contains("não mande SendMessage"), "{texto}");
        assert!(!texto.contains("Consta como em andamento"), "{texto}");
    }
    assert!(c.mandar(AGENTE).contains("retomada automática"));
    // Acabou o fork sem relatório: volta a valer o SendMessage.
    c.mudar(|s| {
        s["retomada_pid"] = json!(pid_morto());
        s["retomada_relatorio"] = json!(false);
    });
    let texto = perguntar(&c, "simples");
    assert!(texto.contains("Consta como em andamento"), "{texto}");
    assert_eq!(c.mandar(AGENTE), "");
}

/// Antes do reset, a decisão diz o mesmo que o recado: só depois da hora, sem substituto.
#[test]
fn com_o_limite_fechado_a_decisao_manda_esperar_o_reset() {
    let c = Cena::nova();
    let hora = (agora() + 2 * 3600).rem_euclid(86_400) / 3600;
    let ampm = if hora < 12 { "am" } else { "pm" };
    let doze = if hora % 12 == 0 { 12 } else { hora % 12 };
    let mut parada = limite(900);
    parada["message"]["content"][0]["text"] = json!(format!(
        "You've hit your session limit · resets {doze}:00{ampm} (UTC)"
    ));
    tarefa_com_subagente(&c, parada);
    c.verificar();
    let recado = c.acordar();
    assert!(recado.contains("Não abra substituto"), "{recado}");
    let texto = perguntar(&c, "simples");
    assert!(texto.contains("responda você mesmo"), "{texto}");
    assert!(texto.contains("SendMessage só depois de"), "{texto}");
    assert!(!texto.contains("Consta como em andamento"), "{texto}");
}

/// Com o aviso de esperar, a linha geral de continuação sai; sem ele, continua.
#[test]
fn aviso_de_esperar_tira_a_linha_geral_de_continuacao() {
    for no_inicio in [true, false] {
        let c = Cena::nova();
        c.p.config(|v| v["regras"]["no_inicio"] = json!(no_inicio));
        tarefa_com_subagente(&c, limite(900));
        em_retomada(&c, std::process::id());
        let texto = perguntar(&c, "rotina");
        assert!(texto.contains("não mande SendMessage"), "{texto}");
        assert!(!texto.contains("É continuação"), "{no_inicio}: {texto}");
        c.mudar(|s| {
            s["retomada_pid"] = json!(pid_morto());
            s["retomada_relatorio"] = json!(false);
        });
        let texto = perguntar(&c, "rotina");
        assert!(!texto.contains("não mande SendMessage"), "{texto}");
        let linha = if no_inicio {
            "prefira SendMessage"
        } else {
            "continue com SendMessage em vez de abrir outro."
        };
        assert!(texto.contains("É continuação"), "{no_inicio}: {texto}");
        assert!(texto.contains(linha), "{no_inicio}: {texto}");
    }
}

/// O recado na fila manda retomar o subagente; se o fork começa antes da entrega, ele não sai.
#[test]
fn recado_na_fila_cai_quando_o_fork_assume() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando(), limite(900)], 900);
    c.verificar();
    assert!(c.estado()["recados"].to_string().contains(AGENTE));
    em_retomada(&c, std::process::id());
    let mut v = c.estado();
    v["recados"].as_array_mut().unwrap().push(json!({
        "em": iso(agora()), "destino": "s1", "assunto": "inicio", "texto": "Início: x",
        "pasta": c.p.raiz(), "entregue_em": null}));
    fs::write(c.p.base().join("continuidade/estado.json"), v.to_string()).unwrap();
    c.verificar();
    let texto = c.acordar();
    assert!(texto.contains("não retome aqui"), "{texto}");
    assert!(!texto.contains("SendMessage"), "{texto}");
}

/// `Agent` e `SendMessage`, em qualquer ordem, não chamam dois agentes para o mesmo worktree.
#[test]
fn mensagem_e_lancamento_dividem_a_mesma_reserva() {
    let entrega = json!({"type": "assistant", "message": {"content": [
        {"type": "tool_use", "name": "SubagentHandback", "input": {}}]}});
    let c = Cena::nova();
    let pedido = format!("Trabalhe em {}.", c.worktree().display());
    c.subagente("fez", &[c.editando(), entrega.clone()], 100);
    c.subagente("outro", &[c.editando(), entrega.clone()], 100);
    assert_eq!(c.lancar_como("toolu_1", &pedido), "");
    assert!(c.mandar("fez").contains("acabou de ser chamado"));

    let c = Cena::nova();
    let pedido = format!("Trabalhe em {}.", c.worktree().display());
    c.subagente("fez", &[c.editando(), entrega.clone()], 100);
    c.subagente("outro", &[c.editando(), entrega.clone()], 100);
    assert_eq!(c.mandar("fez"), "");
    assert_eq!(c.mandar("fez"), "", "a reserva é dele mesmo");
    assert!(c.mandar("outro").contains("deny"));
    assert!(c.lancar(&pedido).contains("deny"));
    // Ele respondeu e terminou: o worktree fica livre antes do prazo da reserva.
    let arq = c.p.base().join("continuidade/estado.json");
    let mut v = c.estado();
    v["reservas_worktree"][0]["em"] = json!(iso(agora() - 30));
    fs::write(arq, v.to_string()).unwrap();
    c.subagente("fez", &[c.editando(), entrega], 5);
    assert_eq!(c.lancar(&pedido), "");
}

/// Um estado truncado tem as outras sessões: a cópia fica, e o log diz onde.
#[test]
fn estado_ilegivel_e_copiado_antes_de_regravar() {
    let c = Cena::nova();
    let pasta = c.p.base().join("continuidade");
    let copias = || {
        fs::read_dir(&pasta)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.to_string_lossy().contains("estado.ilegivel-"))
            .collect::<Vec<_>>()
    };
    c.evento("Stop", json!({}));
    assert!(copias().is_empty());
    let truncado = br#"{"versao": 1, "sessoes": {"outra": {"pedido": "\xff"#;
    fs::write(pasta.join("estado.json"), truncado).unwrap();
    c.p.rodar(&["verificar", "--seco"], "");
    assert!(copias().is_empty(), "só quem grava precisa da cópia");
    c.evento("Stop", json!({}));
    c.evento("Stop", json!({}));
    let lista = copias();
    assert_eq!(lista.len(), 1, "uma cópia por estrago");
    assert_eq!(fs::read(&lista[0]).unwrap(), truncado);
    assert!(c.estado()["sessoes"]["s1"].is_object());
    let log = fs::read_to_string(pasta.join("log.jsonl")).unwrap();
    let nome = lista[0].file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        log.contains("estado_ilegivel") && log.contains(&nome),
        "{log}"
    );
}

/// Parada num pedido de permissão, a sessão está `waiting`: a continuação não se perdeu.
#[test]
fn continuacao_esperando_permissao_nao_gera_fork() {
    for (status, retoma) in [("waiting", false), ("busy", false), ("idle", true)] {
        let c = Cena::nova();
        c.evento("StopFailure", json!({"error": "rate_limit"}));
        c.mudar(|s| s["proxima_verificacao"] = json!(iso(agora() - 60)));
        c.verificar();
        assert!(!c.acordar().is_empty());
        c.mudar(|s| s["continuacao_em"] = json!(iso(agora() - 660)));
        let registro = c.p.base().join("usuario/sessions/1.json");
        let mut v: Value = serde_json::from_str(&fs::read_to_string(&registro).unwrap()).unwrap();
        v["status"] = json!(status);
        fs::write(&registro, v.to_string()).unwrap();
        let saida = c.verificar();
        assert_eq!(
            saida.contains("retomar (fork)"),
            retoma,
            "{status}: {saida}"
        );
    }
}

/// Cena pronta para a verificação iniciar o fork, com um subagente parado, e o `claude` dado por `script`.
#[cfg(unix)]
fn cena_do_fork(script: &str) -> Cena {
    use std::os::unix::fs::PermissionsExt;
    let c = Cena::nova();
    let bin = c.p.base().join("claude-falso");
    fs::write(&bin, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(
        c.p.base().join("continuidade/config.json"),
        json!({"claude_bin": bin, "retomada_destacada": false}).to_string(),
    )
    .unwrap();
    c.subagente(AGENTE, &[c.editando(), limite(900)], 900);
    c.evento("StopFailure", json!({"error": "rate_limit"}));
    c.mudar(|s| {
        s["proxima_verificacao"] = json!(iso(agora() - 60));
        s["limite"]["chamada_em"] = json!(iso(agora() - 900));
    });
    c
}

/// O fork falhou: a original recebe a falha e o subagente a retomar, e não o início vencido.
#[cfg(unix)]
#[test]
fn fork_que_falha_devolve_o_subagente_a_original() {
    let c = cena_do_fork("exit 1");
    assert!(c.verificar().contains("retomar (fork)"));
    let texto = c.acordar();
    assert!(texto.contains("sem deixar relatório (código 1)"), "{texto}");
    assert!(
        texto.contains(&format!(
            "PODE RETOMAR agora com SendMessage para `{AGENTE}`"
        )),
        "{texto}"
    );
    assert!(!texto.contains("Início:"), "{texto}");
    assert!(!texto.contains("confira o relatório dela"), "{texto}");
    assert_eq!(c.mandar(AGENTE), "");
    // Uma vez só.
    c.verificar();
    assert_eq!(c.acordar(), "");
}

/// A original leu o aviso de início com o fork no ar; a falha posterior chega num recado novo.
#[cfg(unix)]
#[test]
fn falha_do_fork_chega_a_quem_ja_leu_o_inicio() {
    let c = cena_do_fork("while [ ! -e \"$0.fim\" ]; do sleep 0.1; done; exit 1");
    std::thread::scope(|t| {
        let verificacao = t.spawn(|| c.verificar());
        let sinal = c.p.base().join("continuidade/sinais/s1");
        let prazo = SystemTime::now() + Duration::from_secs(20);
        while !sinal.is_file() && SystemTime::now() < prazo {
            std::thread::sleep(Duration::from_millis(50));
        }
        let texto = c.acordar();
        // Solta o fork antes de conferir: uma falha aqui não pode deixar o processo preso.
        fs::write(c.p.base().join("claude-falso.fim"), "").unwrap();
        verificacao.join().unwrap();
        assert!(
            texto.contains("Início:") && texto.contains("não retome aqui"),
            "{texto}"
        );
    });
    let texto = c.acordar();
    assert!(
        texto.contains("sem deixar relatório") && texto.contains("PODE RETOMAR"),
        "{texto}"
    );
}

/// O trabalhador morreu sem registrar nada, depois de uma mensagem do dono mudar a situação.
#[test]
fn trabalhador_morto_sem_relatorio_e_avisado() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando(), limite(900)], 900);
    em_retomada(&c, pid_morto());
    c.mudar(|s| {
        s["situacao"] = json!("em_andamento");
        s["retomada_relatorio"] = json!(false);
    });
    c.verificar();
    let texto = c.acordar();
    assert!(texto.contains("o processo dela morreu"), "{texto}");
    assert!(texto.contains("PODE RETOMAR"), "{texto}");
}

/// O fork parou no limite e vai tentar de novo: o trabalho ainda é dele.
#[test]
fn fork_a_espera_de_nova_tentativa_segue_com_o_trabalho() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando(), limite(900)], 900);
    em_retomada(&c, pid_morto());
    c.mudar(|s| {
        s["situacao"] = json!("continuada");
        s["retomada_relatorio"] = json!(false);
    });
    let mut v = c.estado();
    v["sessoes"]["f1"] = json!({"origem": "s1", "situacao": "limite",
        "proxima_verificacao": iso(agora() + 3600)});
    let arq = c.p.base().join("continuidade/estado.json");
    fs::write(&arq, v.to_string()).unwrap();
    c.verificar();
    assert_eq!(c.acordar(), "");
    assert!(c.mandar(AGENTE).contains("retomada automática"));
    // Desistiu: volta para a original.
    v = c.estado();
    v["sessoes"]["f1"]["situacao"] = json!("abandonada");
    fs::write(&arq, v.to_string()).unwrap();
    c.verificar();
    assert!(c.acordar().contains("PODE RETOMAR"));
}

/// Com o relatório entregue, a original confere o que o fork fez antes de retomar.
#[cfg(unix)]
#[test]
fn fork_com_relatorio_nao_manda_retomar() {
    let c = cena_do_fork(
        r#"echo '{"type":"result","subtype":"success","is_error":false,"result":"entrega do fork","session_id":"s1"}'"#,
    );
    // O relatório só acorda uma sessão livre.
    let registro = c.p.base().join("usuario/sessions/1.json");
    let v = fs::read_to_string(&registro).unwrap();
    fs::write(&registro, v.replace("busy", "idle")).unwrap();
    c.verificar();
    let texto = c.acordar();
    assert!(texto.contains("entrega do fork"), "{texto}");
    assert!(
        !texto.contains("PODE RETOMAR") && !texto.contains("Início:"),
        "{texto}"
    );
    assert!(!c.estado()["recados"]
        .to_string()
        .contains("sem deixar relatório"));
}

/// Depois de um fork COM relatório, a decisão avisa o mesmo que a lista: conferir antes.
#[test]
fn com_relatorio_do_fork_a_decisao_manda_conferir_antes_de_retomar() {
    let c = Cena::nova();
    tarefa_com_subagente(&c, limite(900));
    em_retomada(&c, pid_morto());
    c.mudar(|s| {
        s["situacao"] = json!("continuada");
        s["retomada_relatorio"] = json!(true);
    });
    let aviso = "confira o relatório dela antes de retomar";
    for nivel in ["simples", "rotina"] {
        let texto = perguntar(&c, nivel);
        assert!(texto.contains(aviso), "{nivel}: {texto}");
        assert!(!texto.contains("Consta como em andamento"), "{texto}");
    }
    let lista = c.p.rodar(&["subagentes"], "").1;
    assert!(lista.contains(aviso), "{lista}");
}

/// Um subagente parado e outro livre: fora da resposta direta, o livre também é citado.
#[test]
fn aviso_cita_o_livre_ao_lado_do_parado() {
    let c = Cena::nova();
    tarefa_com_subagente(&c, limite(900));
    let pedido = json!({"subagent_type": "general-purpose", "model": "sonnet"});
    for (nome, resposta) in [
        ("PreToolUse", json!(null)),
        (
            "PostToolUse",
            json!({"agentId": "a9livre", "status": "async_launched"}),
        ),
    ] {
        c.evento(
            nome,
            json!({"tool_name": "Agent", "tool_use_id": "u2", "tool_input": pedido,
                   "tool_response": resposta}),
        );
    }
    // Parou depois do início do fork: não é ele quem faz o trabalho.
    c.subagente("a9livre", &[c.editando(), limite(30)], 30);
    em_retomada(&c, std::process::id());
    for nivel in ["simples", "rotina"] {
        let texto = perguntar(&c, nivel);
        assert!(texto.contains("não mande SendMessage"), "{nivel}: {texto}");
        assert!(
            texto.contains("Consta como em andamento nesta tarefa: `a9livre`"),
            "{nivel}: {texto}"
        );
    }
}

/// Outra sessão concluiu o trabalho: encerrado, o subagente sai da lista, dos recados e da
/// decisão, e libera o worktree. Se voltar a escrever, conta de novo.
#[test]
fn encerrar_tira_o_subagente_de_todas_as_listas() {
    let c = Cena::nova();
    tarefa_com_subagente(&c, limite(900));
    c.verificar();
    let recado = c.estado()["recados"].to_string();
    assert!(recado.contains("PODE RETOMAR"), "{recado}");
    assert!(recado.contains("subagentes encerrar"), "{recado}");
    let wt = c.worktree().display().to_string();
    // Pedido completo: a conferência do pedido não o devolve antes da guarda.
    let pedido = format!("Corrija {wt}/a.rs. Pronto quando os testes passarem.");
    let recusa = c.lancar(&pedido);
    assert!(recusa.contains("já tem um agente"), "{recusa}");

    let (codigo, saida, erro) = c.p.rodar(&["subagentes", "encerrar", AGENTE], "");
    assert_eq!(codigo, 0, "{erro}");
    assert!(saida.contains("encerrado"), "{saida}");
    let lista = c.p.rodar(&["subagentes"], "").1;
    assert!(!lista.contains(AGENTE), "{lista}");
    // O recado que já estava na fila também cai.
    c.verificar();
    assert_eq!(c.acordar(), "");
    let texto = perguntar(&c, "simples");
    assert!(texto.contains("já concluiu o trabalho dele"), "{texto}");
    assert!(!texto.contains("Consta como em andamento"), "{texto}");
    let saida = c.lancar(&pedido);
    assert!(!saida.contains("deny"), "{saida}");

    // Retomado de propósito e parado outra vez, depois do encerramento.
    let arq = c.p.base().join("continuidade/estado.json");
    let mut v = c.estado();
    v["agentes_encerrados"][AGENTE] = json!(iso(agora() - 1000));
    fs::write(arq, v.to_string()).unwrap();
    assert!(c.p.rodar(&["subagentes"], "").1.contains(AGENTE));
}

#[test]
fn encerrar_recusa_desconhecido_e_quem_trabalha() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando()], 5);
    let (codigo, _, erro) =
        c.p.rodar(&["subagentes", "encerrar", AGENTE, "nao-existe"], "");
    assert_eq!(codigo, 1);
    assert!(erro.contains("ainda está trabalhando"), "{erro}");
    assert!(erro.contains("nenhum subagente com este id"), "{erro}");
    assert!(c.p.rodar(&["subagentes"], "").1.contains(AGENTE));
    assert_eq!(c.p.rodar(&["subagentes", "encerrar"], "").0, 2);
}

/// O `SendMessage` pelo nome dado no lançamento passa pela mesma guarda que o do id.
#[test]
fn mensagem_pelo_nome_tambem_e_recusada() {
    let c = Cena::nova();
    c.evento(
        "PreToolUse",
        json!({"tool_name": "Agent", "tool_use_id": "u7",
               "tool_input": {"subagent_type": "x", "name": "corretor", "prompt": "corrija"}}),
    );
    c.subagente(AGENTE, &[c.editando(), limite(900)], 900);
    c.chamada_de(AGENTE, "u7");
    c.subagente("outro", &[c.editando()], 5);
    for alvo in [AGENTE, "corretor"] {
        let texto = c.mandar(alvo);
        assert!(texto.contains("está em uso"), "{alvo}: {texto}");
    }
    assert_eq!(c.mandar("ninguem"), "");
    // Livre o worktree, a mensagem pelo nome reserva como a do id.
    c.subagente("outro", &[c.editando()], 3 * 3600);
    assert_eq!(c.mandar("corretor"), "");
    let reservas = c.estado()["reservas_worktree"].to_string();
    assert!(reservas.contains(AGENTE), "{reservas}");
}

/// Caminho relativo e a própria pasta da sessão reservam o worktree, como o absoluto.
#[test]
fn pedido_sem_caminho_absoluto_reserva_o_worktree() {
    let c = Cena::nova();
    c.worktree();
    assert_eq!(c.lancar_como("u1", "crie `../wt/novo.rs`"), "");
    assert!(c
        .lancar_como("u2", "ajuste ../wt.")
        .contains("acabou de ser chamado"));
    assert_eq!(
        c.lancar_como("u3", "somente leitura: ../wt\nconfira ../wt/a.rs"),
        ""
    );
    // "e/ou" não é caminho, e a pasta do projeto não é worktree ligado.
    assert_eq!(c.lancar_como("u4", "corrija isto e/ou aquilo"), "");

    // Sessão aberta dentro do worktree, pedido sem caminho nenhum: vale para todo tipo que edita,
    // e a recusa ensina a linha que libera a pesquisa.
    let c = Cena::nova();
    let pasta = c.worktree();
    let lancar = |chamada: &str, prompt: &str| {
        c.evento(
            "PreToolUse",
            json!({"tool_name": "Agent", "tool_use_id": chamada, "cwd": pasta,
                   "tool_input": {"subagent_type": "rust-implementador", "prompt": prompt}}),
        )
        .1
    };
    assert_eq!(lancar("u1", "corrija o defeito"), "");
    assert!(lancar("u2", "corrija e/ou teste").contains("acabou de ser chamado"));
    assert_eq!(lancar("u3", "somente leitura: ./\nrevise"), "");
}

/// O recado do próprio subagente e o "Fim" do fork saem juntos: ele aparece uma vez.
#[test]
fn subagente_nao_se_repete_na_mesma_entrega() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando(), limite(900)], 900);
    em_retomada(&c, pid_morto());
    c.mudar(|s| {
        s["situacao"] = json!("concluida");
        s["retomada_relatorio"] = json!(false);
    });
    c.verificar();
    let recados = c.estado()["recados"].clone();
    assert_eq!(recados.as_array().unwrap().len(), 2, "{recados}");
    let texto = c.acordar();
    assert!(texto.contains("Fim:"), "{texto}");
    assert_eq!(texto.matches("PODE RETOMAR").count(), 1, "{texto}");
}

/// Pesquisas paralelas de dentro do worktree: a segunda é recusada até declarar que só lê.
#[test]
fn segunda_pesquisa_no_worktree_da_sessao_precisa_declarar_leitura() {
    let c = Cena::nova();
    let pasta = c.worktree();
    let lancar = |tipo: &str, chamada: &str, prompt: &str| {
        c.evento(
            "PreToolUse",
            json!({"tool_name": "Agent", "tool_use_id": chamada, "cwd": pasta,
                   "tool_input": {"subagent_type": tipo, "prompt": prompt}}),
        )
        .1
    };
    assert_eq!(lancar("general-purpose", "u1", "pesquise a causa"), "");
    let recusa = lancar("general-purpose", "u2", "pesquise a solução");
    assert!(recusa.contains("somente leitura: "), "{recusa}");
    let livre = "pesquise a solução\nsomente leitura: ./";
    assert_eq!(lancar("general-purpose", "u3", livre), "");
    assert_eq!(lancar("Explore", "u4", "procure o arquivo"), "");
}

/// Limite, retomada e trabalho de novo: a hora que vale é a da última escrita, não a do erro.
#[test]
fn atividade_depois_do_limite_e_a_da_ultima_escrita() {
    let mensagem = json!({"type": "user", "message": {"content": "siga"}});
    let entrega = json!({"type": "assistant", "message": {"content": [
        {"type": "tool_use", "name": "SubagentHandback", "input": {}}]}});
    let c = Cena::nova();
    c.subagente("fez", &[c.editando(), limite(900)], 900);
    c.subagente("outro", &[c.editando(), entrega.clone()], 100);
    assert_eq!(c.mandar("fez"), "");
    assert!(c.mandar("outro").contains("acabou de ser chamado"));
    // Ele respondeu e terminou depois da mensagem: a reserva cai sem esperar os 120 s.
    let arq = c.p.base().join("continuidade/estado.json");
    let mut v = c.estado();
    v["reservas_worktree"][0]["em"] = json!(iso(agora() - 60));
    fs::write(&arq, v.to_string()).unwrap();
    let linhas = [c.editando(), limite(900), mensagem.clone(), entrega];
    c.subagente("fez", &linhas, 5);
    assert_eq!(c.mandar("outro"), "");

    // Encerrado depois do limite, retomado e travado: volta à lista.
    let c = Cena::nova();
    let linhas = [c.editando(), limite(5 * 3600), mensagem, c.editando()];
    c.subagente(AGENTE, &linhas, 3 * 3600);
    let arq = c.p.base().join("continuidade/estado.json");
    let mut v = c.estado();
    v["agentes_encerrados"] = json!({AGENTE: iso(agora() - 4 * 3600)});
    fs::write(&arq, v.to_string()).unwrap();
    let lista = c.p.rodar(&["subagentes"], "").1;
    assert!(lista.contains(AGENTE), "{lista}");
    assert!(lista.contains("sem atividade"), "{lista}");
}

/// Com a retomada em fork no ar, encerrar liberaria o `SendMessage` e duplicaria o trabalho.
#[test]
fn encerrar_recusa_quem_esta_com_a_retomada_em_fork() {
    let c = Cena::nova();
    c.subagente(AGENTE, &[c.editando(), limite(900)], 900);
    em_retomada(&c, std::process::id());
    let (codigo, _, erro) = c.p.rodar(&["subagentes", "encerrar", AGENTE], "");
    assert_eq!(codigo, 1);
    assert!(erro.contains("retomada automática"), "{erro}");
    assert!(c.mandar(AGENTE).contains("retomada automática"));
    // Acabada a retomada, com relatório, o encerramento passa.
    c.mudar(|s| {
        s["situacao"] = json!("concluida");
        s["retomada_pid"] = json!(pid_morto());
        s["retomada_relatorio"] = json!(true);
    });
    let (codigo, _, erro) = c.p.rodar(&["subagentes", "encerrar", AGENTE], "");
    assert_eq!(codigo, 0, "{erro}");
}
