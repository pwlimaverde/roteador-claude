//! Retenção dos arquivos de estado do projeto, no `SessionStart`, no máximo uma vez por dia.
//!
//! Apaga arquivos: só dentro da pasta de estado, só com nome no formato esperado e sem seguir
//! links. Relatórios finais, o índice e os contadores não entram.

use crate::armazem::{gravar_json, ler_json, travar};
use crate::brutos;
use crate::caminhos::Caminhos;
use crate::execucao;
use crate::relogio::agora;
use crate::sessao;
use crate::tarefas;
use roteador_nucleo::json::{campo, numero};
use roteador_nucleo::tempo::{escrever_iso, ler_iso};
use serde_json::{json, Value};
use std::fs;
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

const DIA: i64 = 86_400;

/// Prazo em segundos de `retencao.<chave>`; 0 desliga. Um valor sem sentido também desliga: na
/// dúvida, nada é apagado.
fn prazo(config: &Value, chave: &str, padrao: i64) -> Option<i64> {
    let dias = match campo(campo(config, "retencao"), chave) {
        Value::Null => padrao,
        v => numero(v).filter(|n| (1.0..=36_500.0).contains(n))? as i64,
    };
    Some(dias * DIA)
}

/// Limpa o que venceu. Erros são ignorados: a sessão não depende disto.
pub fn limpar(c: &Caminhos, config: &Value) {
    if c.estado.is_dir() {
        let _ = limpar_uma_vez_por_dia(c, config);
    }
}

fn limpar_uma_vez_por_dia(c: &Caminhos, config: &Value) -> io::Result<()> {
    // Sem espera: se outra sessão está limpando, esta não tem o que fazer.
    let _trava = travar(&c.estado.join("retencao.lock"), Duration::ZERO)?;
    let marca = c.estado.join("retencao.json");
    let ultima = ler_json(&marca).and_then(|v| ler_iso(campo(&v, "em").as_str()?));
    if ultima.is_some_and(|u| (0..DIA).contains(&(agora() - u))) {
        return Ok(());
    }
    limpar_tarefas(c, config)?;
    if let Some(p) = prazo(config, "sessao_dias", 30) {
        apagar_antigos(&c.estado.join("sessoes"), "json", p);
        apagar_antigos(&c.estado.join(sessao::PASTA), "json", p);
    }
    if let Some(p) = prazo(config, "brutos_dias", 30) {
        // `relatorios` como link levaria para fora da pasta de estado.
        if pasta_de_verdade(&c.estado.join("relatorios")) {
            apagar_antigos(&brutos::pasta(c), "md", p);
        }
    }
    gravar_json(&marca, &json!({"em": escrever_iso(agora())}))
}

fn limpar_tarefas(c: &Caminhos, config: &Value) -> io::Result<()> {
    let parada = prazo(config, "tarefa_parada_dias", 14);
    let final_ = prazo(config, "tarefa_final_dias", 90);
    if (parada.is_none() && final_.is_none()) || !pasta_de_verdade(&c.tarefas) {
        return Ok(());
    }
    let pendentes = execucao::pendentes(&c.execucao);
    let em_execucao = |id: &str, tarefa: &Value| {
        let slug = campo(tarefa, "execucao_slug").as_str();
        pendentes.iter().any(|e| {
            campo(e, "tarefa_id").as_str() == Some(id)
                || (slug.is_some() && campo(e, "slug").as_str() == slug)
        })
    };
    tarefas::limpar(&c.tarefas, |id, tarefa| {
        let idade = campo(tarefa, "atualizada_em")
            .as_str()
            .and_then(ler_iso)
            .map(|t| agora() - t);
        let venceu = |p: Option<i64>| idade.zip(p).is_some_and(|(i, p)| i > p);
        let destino = match campo(tarefa, "estado").as_str() {
            Some("aberta" | "em_andamento") if venceu(parada) => tarefas::Destino::Abandonar,
            Some("concluida" | "abandonada") if venceu(final_) => tarefas::Destino::Apagar,
            _ => return tarefas::Destino::Manter,
        };
        if em_execucao(id, tarefa) {
            tarefas::Destino::Manter
        } else {
            destino
        }
    })
}

fn pasta_de_verdade(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

/// Apaga os arquivos `<nome>.<extensao>` sem escrita há mais de `prazo` segundos.
fn apagar_antigos(pasta: &Path, extensao: &str, prazo: i64) {
    if !pasta_de_verdade(pasta) {
        return;
    }
    let prazo = Duration::from_secs(prazo.unsigned_abs());
    for e in fs::read_dir(pasta).into_iter().flatten().flatten() {
        let nome = e.file_name();
        let nome_ok = nome
            .to_str()
            .and_then(|n| n.strip_suffix(extensao)?.strip_suffix('.'))
            .is_some_and(|n| brutos::id_valido(n) && !n.starts_with('_'));
        // `DirEntry::metadata` não segue links.
        let velho = e.metadata().is_ok_and(|m| {
            m.is_file()
                && m.modified()
                    .ok()
                    .and_then(|t| SystemTime::now().duration_since(t).ok())
                    .is_some_and(|i| i > prazo)
        });
        if nome_ok && velho {
            let _ = fs::remove_file(e.path());
        }
    }
}
