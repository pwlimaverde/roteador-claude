//! `roteador tarefa listar|mostrar|fechar`: mesma saída de `roteador.py --cli tarefas`,
//! sobre a biblioteca de tarefas (`tarefas.rs`).

use crate::armazem::texto_json;
use crate::caminhos::Caminhos;
use crate::relogio::agora;
use crate::tarefas;
use roteador_nucleo::json::campo;
use roteador_nucleo::tempo::ler_iso;
use serde_json::Value;

/// Uma linha da lista: id, estado, especialista, há quanto tempo e título.
fn linha(resumo: &Value, momento: i64) -> String {
    let idade = match campo(resumo, "atualizada_em").as_str().and_then(ler_iso) {
        Some(t) => {
            let minutos = (momento - t).div_euclid(60);
            if minutos < 60 {
                format!("{minutos} min")
            } else if minutos < 2880 {
                format!("{} h", minutos.div_euclid(60))
            } else {
                format!("{} d", minutos.div_euclid(1440))
            }
        }
        None => "?".into(),
    };
    let especialista = campo(resumo, "especialista")
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("—");
    let titulo = campo(resumo, "titulo").as_str().unwrap_or("");
    let id = campo(resumo, "id").as_str().unwrap_or("None");
    let estado = campo(resumo, "estado").as_str().unwrap_or("None");
    format!("{id} · {estado} · {especialista} · há {idade} · {titulo}")
}

pub fn listar(c: &Caminhos, todas: bool) -> i32 {
    let momento = agora();
    let itens = tarefas::listar(&c.tarefas, None, todas);
    if itens.is_empty() {
        println!("nenhuma tarefa aberta");
    } else {
        let linhas: Vec<String> = itens.iter().map(|r| linha(r, momento)).collect();
        println!("{}", linhas.join("\n"));
    }
    0
}

pub fn mostrar(c: &Caminhos, id: &str) -> i32 {
    match tarefas::ler(&c.tarefas, id) {
        Some(t) => {
            println!("{}", texto_json(&t, 2));
            0
        }
        None => {
            eprintln!("tarefa {id} não existe");
            1
        }
    }
}

pub fn fechar(c: &Caminhos, id: &str, abandonar: bool) -> i32 {
    if tarefas::ler(&c.tarefas, id).is_none() {
        eprintln!("tarefa {id} não existe");
        return 1;
    }
    let estado = if abandonar { "abandonada" } else { "concluida" };
    if let Err(erro) =
        tarefas::transicionar(&c.tarefas, id, estado, Some(&format!("fechada_{estado}")))
    {
        eprintln!("erro: {erro}");
        return 1;
    }
    mostrar(c, id)
}
