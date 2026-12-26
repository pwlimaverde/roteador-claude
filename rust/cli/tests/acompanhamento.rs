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
        self.evento(
            "PreToolUse",
            json!({"tool_name": "Agent",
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
    // Citar o worktree só para proibir não o ocupa.
    assert_eq!(c.lancar(&format!("Não mexa em `{}`.", w.display())), "");
}

#[test]
fn mensagem_nao_acorda_agente_em_worktree_ocupado() {
    let c = Cena::nova();
    c.subagente("parado", &[c.editando(), limite(60)], 60);
    let mandar = || {
        c.evento(
            "PreToolUse",
            json!({"tool_name": "SendMessage", "tool_input": {"to": "parado", "message": "siga"}}),
        )
        .1
    };
    assert_eq!(mandar(), "");
    c.subagente(AGENTE, &[c.editando()], 5);
    assert!(mandar().contains("deny"));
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

fn agora() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}
