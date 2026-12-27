//! Retenção: cada prazo, cada exceção e a frequência.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod apoio;

use apoio::Projeto;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

const VELHA: &str = "2020-01-01T00:00:00+00:00";

struct Cenario(Projeto);

impl Cenario {
    fn novo() -> Self {
        let c = Cenario(Projeto::novo());
        fs::create_dir_all(c.0.estado().join("tarefas")).unwrap();
        c
    }
    fn tarefas(&self, itens: &[(&str, &str, &str)]) {
        let pasta = self.0.estado().join("tarefas");
        let mut indice = json!({"versao": 1, "contadores": {"20991231": 7}, "tarefas": {}});
        for (id, estado, quando) in itens {
            let t = json!({"id": id, "titulo": "x", "estado": estado, "atualizada_em": quando,
                "criada_em": quando, "historico": [], "sessoes": [], "subagentes": []});
            fs::write(pasta.join(format!("{id}.json")), t.to_string()).unwrap();
            indice["tarefas"][id] = t;
        }
        fs::write(pasta.join("indice.json"), indice.to_string()).unwrap();
    }
    fn arquivo(&self, relativo: &str, dias: u64) -> PathBuf {
        let arq = self.0.estado().join(relativo);
        fs::create_dir_all(arq.parent().unwrap()).unwrap();
        fs::write(&arq, "{}").unwrap();
        let quando = SystemTime::now() - Duration::from_secs(dias * 86_400);
        let f = fs::File::options().write(true).open(&arq).unwrap();
        f.set_modified(quando).unwrap();
        arq
    }
    /// Início de uma sessão; sem a marca do dia, para poder repetir.
    fn limpar(&self) {
        let _ = fs::remove_file(self.0.estado().join("retencao.json"));
        self.iniciar();
    }
    fn iniciar(&self) {
        self.0.evento("SessionStart", json!({"source": "startup"}));
    }
    fn estado(&self, id: &str) -> Option<String> {
        let arq = self.0.estado().join(format!("tarefas/{id}.json"));
        let t: Value = serde_json::from_str(&fs::read_to_string(arq).ok()?).unwrap();
        Some(t["estado"].as_str().unwrap().to_string())
    }
}

fn ha(dias: u64) -> String {
    let s = SystemTime::now() - Duration::from_secs(dias * 86_400);
    let s = s.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs();
    roteador_nucleo::tempo::escrever_iso(s as i64)
}

#[test]
fn tarefas_paradas_sao_abandonadas_e_as_finais_apagadas() {
    let c = Cenario::novo();
    let (d13, d15, d89, d91) = (ha(13), ha(15), ha(89), ha(91));
    c.tarefas(&[
        ("T-20260101-0001", "em_andamento", &d15),
        ("T-20260101-0002", "aberta", &d15),
        ("T-20260101-0003", "em_andamento", &d13),
        ("T-20260101-0004", "aguardando_dono", VELHA),
        ("T-20260101-0005", "pausada_limite", VELHA),
        ("T-20260101-0006", "concluida", &d91),
        ("T-20260101-0007", "abandonada", &d91),
        ("T-20260101-0008", "concluida", &d89),
        ("T-20260101-0009", "em_andamento", VELHA),
        ("T-20260101-0010", "concluida", "sem data"),
    ]);
    // Execução pendente segura a tarefa.
    let exec = c.0.estado().join("execucao");
    fs::create_dir_all(&exec).unwrap();
    let e = json!({"slug": "x", "situacao": "bloqueado", "tarefa_id": "T-20260101-0009"});
    fs::write(exec.join("x.json"), e.to_string()).unwrap();
    c.limpar();
    let esperado = [
        Some("abandonada"),
        Some("abandonada"),
        Some("em_andamento"),
        Some("aguardando_dono"),
        Some("pausada_limite"),
        None,
        None,
        Some("concluida"),
        Some("em_andamento"),
        Some("concluida"),
    ];
    let indice = c.0.json("tarefas/indice.json");
    for (i, e) in esperado.iter().enumerate() {
        let id = format!("T-20260101-{:04}", i + 1);
        assert_eq!(c.estado(&id).as_deref(), *e, "{id}");
        assert_eq!(indice["tarefas"][&id]["estado"].as_str(), *e, "{id}");
    }
    assert_eq!(indice["contadores"]["20991231"], 7);
    // Reversível: a abandonada não é apagada na limpeza seguinte.
    c.limpar();
    assert_eq!(c.estado("T-20260101-0001").as_deref(), Some("abandonada"));
}

/// A tarefa ligada à execução só pelo slug também fica; execução concluída não segura ninguém.
#[test]
fn execucao_segura_a_tarefa_pelo_slug_so_enquanto_pendente() {
    let c = Cenario::novo();
    c.tarefas(&[
        ("T-20260101-0001", "em_andamento", VELHA),
        ("T-20260101-0002", "em_andamento", VELHA),
        ("T-20260101-0003", "concluida", VELHA),
    ]);
    let exec = c.0.estado().join("execucao");
    fs::create_dir_all(&exec).unwrap();
    for (id, slug, situacao) in [
        ("T-20260101-0001", "a", "em_andamento"),
        ("T-20260101-0002", "b", "concluido"),
        ("T-20260101-0003", "c", "aguardando_dono"),
    ] {
        let arq = c.0.estado().join(format!("tarefas/{id}.json"));
        let mut t: Value = serde_json::from_str(&fs::read_to_string(&arq).unwrap()).unwrap();
        t["execucao_slug"] = json!(slug);
        fs::write(arq, t.to_string()).unwrap();
        let e = json!({"slug": slug, "situacao": situacao});
        fs::write(exec.join(format!("{slug}.json")), e.to_string()).unwrap();
    }
    c.limpar();
    let estados = ["1", "2", "3"].map(|n| c.estado(&format!("T-20260101-000{n}")));
    let estados = estados.each_ref().map(|e| e.as_deref());
    assert_eq!(
        estados,
        [Some("em_andamento"), Some("abandonada"), Some("concluida")]
    );
}

/// Os prazos vêm da configuração, e um valor sem sentido desliga: na dúvida, nada muda.
#[test]
fn prazos_da_configuracao_valem_e_valor_invalido_desliga() {
    let c = Cenario::novo();
    let (d2, d4) = (ha(2), ha(4));
    c.tarefas(&[
        ("T-20260101-0001", "em_andamento", &d4),
        ("T-20260101-0002", "em_andamento", &d2),
        ("T-20260101-0003", "concluida", &d4),
        ("T-20260101-0004", "concluida", VELHA),
    ]);
    c.0.config(|v| v["retencao"] = json!({"tarefa_parada_dias": 3, "tarefa_final_dias": "x"}));
    c.limpar();
    assert_eq!(c.estado("T-20260101-0001").as_deref(), Some("abandonada"));
    assert_eq!(c.estado("T-20260101-0002").as_deref(), Some("em_andamento"));
    assert_eq!(c.estado("T-20260101-0004").as_deref(), Some("concluida"));
    c.0.config(|v| v["retencao"] = json!({"tarefa_parada_dias": -1, "tarefa_final_dias": 3}));
    c.limpar();
    assert_eq!(c.estado("T-20260101-0002").as_deref(), Some("em_andamento"));
    assert_eq!(c.estado("T-20260101-0003"), None);
    assert_eq!(c.estado("T-20260101-0004"), None);
}

#[test]
fn arquivos_velhos_saem_e_os_relatorios_ficam() {
    let c = Cenario::novo();
    let some = [
        c.arquivo("sessoes/velha.json", 31),
        c.arquivo("catalogo_sessao/velha.json", 31),
        c.arquivo("relatorios/brutos/a1.md", 31),
    ];
    let fica = [
        c.arquivo("sessoes/nova.json", 29),
        c.arquivo("catalogo_sessao/_ultima.json", 400),
        c.arquivo("relatorios/brutos/a2.md", 29),
        c.arquivo("relatorios/brutos/nome estranho.md", 400),
        c.arquivo("relatorios/2020/01/T-20200101-0001-x.md", 400),
        c.arquivo("relatorios/INDICE.md", 400),
        c.arquivo("sessoes/outro.txt", 400),
    ];
    c.limpar();
    for a in some {
        assert!(!a.exists(), "{}", a.display());
    }
    for a in fica {
        assert!(a.exists(), "{}", a.display());
    }
}

#[cfg(unix)]
#[test]
fn nao_segue_links() {
    let c = Cenario::novo();
    let fora = c.0.base().join("fora");
    fs::create_dir_all(&fora).unwrap();
    let alvo = fora.join("a1.md");
    fs::write(&alvo, "x").unwrap();
    let velho = SystemTime::now() - Duration::from_secs(400 * 86_400);
    let f = fs::File::options().write(true).open(&alvo).unwrap();
    f.set_modified(velho).unwrap();
    let relatorios = c.0.estado().join("relatorios");
    fs::create_dir_all(&relatorios).unwrap();
    std::os::unix::fs::symlink(&fora, relatorios.join("brutos")).unwrap();
    c.limpar();
    assert!(alvo.exists());
}

#[test]
fn uma_vez_por_dia_e_zero_desliga() {
    let c = Cenario::novo();
    c.iniciar();
    let a = c.arquivo("sessoes/velha.json", 31);
    c.iniciar();
    assert!(a.exists(), "segunda limpeza no mesmo dia");
    c.0.config(|v| {
        for (_, dias) in v["retencao"].as_object_mut().unwrap() {
            *dias = json!(0);
        }
    });
    c.tarefas(&[
        ("T-20260101-0001", "em_andamento", VELHA),
        ("T-20260101-0002", "concluida", VELHA),
    ]);
    let b = c.arquivo("relatorios/brutos/a1.md", 400);
    c.limpar();
    assert!(a.exists() && b.exists());
    assert_eq!(c.estado("T-20260101-0001").as_deref(), Some("em_andamento"));
    assert_eq!(c.estado("T-20260101-0002").as_deref(), Some("concluida"));
    // Sem a seção, valem os prazos padrão.
    c.0.config(|v| {
        v.as_object_mut().unwrap().remove("retencao");
    });
    c.limpar();
    assert!(!a.exists() && !b.exists());
}
