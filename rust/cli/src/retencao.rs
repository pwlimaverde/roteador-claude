//! Retenção dos arquivos de estado do projeto, no `SessionStart`, no máximo uma vez por dia. O
//! fechamento das tarefas terminadas é a exceção: roda em todo início de sessão.
//!
//! Apaga arquivos: só dentro da pasta de estado, só com nome no formato esperado e sem seguir
//! links. Relatórios finais, o índice e os contadores não entram.

use crate::armazem::{gravar_json, ler_json, travar};
use crate::brutos;
use crate::caminhos::Caminhos;
use crate::continuidade::Continuidade;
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
const HORA: i64 = 3600;

/// Prazo em segundos de `retencao.<chave>`; 0 desliga. Um valor sem sentido também desliga: na
/// dúvida, nada é apagado.
fn prazo(config: &Value, chave: &str, padrao: i64) -> Option<i64> {
    Some(valor(config, chave, padrao)? * DIA)
}

fn valor(config: &Value, chave: &str, padrao: i64) -> Option<i64> {
    match campo(campo(config, "retencao"), chave) {
        Value::Null => Some(padrao),
        v => numero(v)
            .filter(|n| (1.0..=36_500.0).contains(n))
            .map(|n| n as i64),
    }
}

/// Limpa o que venceu. Erros são ignorados: a sessão não depende disto.
pub fn limpar(c: &Caminhos, config: &Value) {
    if c.estado.is_dir() {
        let _ = fechar_terminadas(c, config);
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

/// Há quanto tempo a tarefa não muda.
fn idade(tarefa: &Value) -> Option<i64> {
    campo(tarefa, "atualizada_em")
        .as_str()
        .and_then(ler_iso)
        .map(|t| agora() - t)
}

/// Conclui a tarefa sem relatório cujo trabalho acabou: todos os subagentes pararam, nenhuma
/// execução está pendente e nada muda há `retencao.tarefa_terminada_horas`, nem na tarefa nem na
/// transcrição deles (o registro não vê quem foi retomado depois de parar). Sem subagente não há
/// como saber, e vale o prazo de `tarefa_parada_dias`.
fn fechar_terminadas(c: &Caminhos, config: &Value) -> io::Result<()> {
    let Some(prazo) = valor(config, "tarefa_terminada_horas", 12).map(|h| h * HORA) else {
        return Ok(());
    };
    let parada = |t: &Value| {
        campo(t, "estado").as_str() == Some("em_andamento") && idade(t).is_some_and(|i| i > prazo)
    };
    // O índice basta para saber se há candidata: quase sempre não há, e nada mais é lido.
    if !pasta_de_verdade(&c.tarefas) || !tarefas::listar(&c.tarefas, None, false).iter().any(parada)
    {
        return Ok(());
    }
    let pendentes = execucao::pendentes(&c.execucao);
    let cont = Continuidade::nova(c);
    let estado = cont.ler_estado();
    let em_aberto = |tarefa: &Value| {
        let textos = |chave: &str, item: fn(&Value) -> &Value| -> Vec<&str> {
            let lista = campo(tarefa, chave).as_array().into_iter().flatten();
            lista.filter_map(|v| item(v).as_str()).collect()
        };
        let mut sessoes = textos("sessoes", |v| v);
        sessoes.extend(campo(tarefa, "sessao_origem").as_str());
        let ids = textos("subagentes", |v| campo(v, "agent_id"));
        cont.trabalho_em_aberto(&estado, &sessoes, &ids, prazo)
    };
    tarefas::limpar(&c.tarefas, |id, tarefa| {
        let pararam = campo(tarefa, "subagentes").as_array().is_some_and(|l| {
            !l.is_empty()
                && l.iter()
                    .all(|s| campo(s, "estado").as_str() == Some("completed"))
        });
        if parada(tarefa) && pararam && !em_execucao(&pendentes, id, tarefa) && !em_aberto(tarefa) {
            tarefas::Destino::Concluir
        } else {
            tarefas::Destino::Manter
        }
    })
}

/// Uma das execuções `pendentes` é desta tarefa?
fn em_execucao(pendentes: &[Value], id: &str, tarefa: &Value) -> bool {
    let slug = campo(tarefa, "execucao_slug").as_str();
    pendentes.iter().any(|e| {
        campo(e, "tarefa_id").as_str() == Some(id)
            || (slug.is_some() && campo(e, "slug").as_str() == slug)
    })
}

fn limpar_tarefas(c: &Caminhos, config: &Value) -> io::Result<()> {
    let parada = prazo(config, "tarefa_parada_dias", 14);
    let final_ = prazo(config, "tarefa_final_dias", 90);
    if (parada.is_none() && final_.is_none()) || !pasta_de_verdade(&c.tarefas) {
        return Ok(());
    }
    let pendentes = execucao::pendentes(&c.execucao);
    tarefas::limpar(&c.tarefas, |id, tarefa| {
        let venceu = |p: Option<i64>| idade(tarefa).zip(p).is_some_and(|(i, p)| i > p);
        let destino = match campo(tarefa, "estado").as_str() {
            Some("aberta" | "em_andamento") if venceu(parada) => tarefas::Destino::Abandonar,
            Some("concluida" | "abandonada") if venceu(final_) => tarefas::Destino::Apagar,
            _ => return tarefas::Destino::Manter,
        };
        if em_execucao(&pendentes, id, tarefa) {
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
