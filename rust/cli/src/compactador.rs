//! Compactação da conversa sem resumo: o Jev diz quais chamadas de ferramenta (e saídas) ainda
//! importam; o resto sai e o que fica continua palavra por palavra.
//!
//! O Claude Code só aceita trocar as mensagens a partir de um módulo JavaScript, então
//! `hooks/compactar.mjs` entrega o evento `session.compact` a `roteador compactar` (stdin) e aplica
//! a resposta. Toda a lógica está aqui. Sem `mensagens` na resposta, vale o resumo do Claude Code.
//!
//! A ideia (duas perguntas por chamada, estado reduzido em estágios) vem do plugin
//! `fast-jev-compaction` 0.3.0 (MIT). Diferenças: textos longos que não são do usuário também entram
//! (relatórios de subagente, que são quase todo o peso de uma sessão coordenadora), o estado vai
//! mascarado, chamadas a subagentes nunca somem, perguntas ao usuário ficam inteiras e um resultado
//! ainda grande é recusado. O que o usuário escreveu nunca é tocado.

use crate::armazem::acrescentar_jsonl;
use crate::caminhos::Caminhos;
use crate::classificador;
use crate::relogio::agora;
use crate::{economia, roteador, segredos, status};
use roteador_nucleo::formato::compacto;
use roteador_nucleo::json::{campo, numero};
use roteador_nucleo::mascarar::{mascarar, mascarar_json};
use roteador_nucleo::tempo::escrever_iso;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MANTER_MIN: f64 = 0.5;
const RECENTES: usize = 6;
const ESTADO_MAX: usize = 20_000;
/// O limite do Jev é 32 mil tokens por pedido.
const PEDIDO_MAX: usize = 30_000;
const PONTA: usize = 300;
/// Menos que o tempo dado ao binário pela ponte (25 s).
const PRAZO: Duration = Duration::from_secs(18);
const PARALELOS: usize = 8;
/// Aceito quando o que sobra cabe em `ALVO` tokens ou em 1/3 do que havia.
const ALVO: usize = 40_000;
/// Abaixo disto de redução não compensa refazer o cache da conversa.
const REDUCAO_MIN: f64 = 0.25;
const LOG_MAX: u64 = 1 << 20;

const CONTEXTO: &str = "A coding assistant conversation is being compacted to free context. `history` is the whole conversation so far, oldest first; tool outputs are replaced by a short note and long texts may be abridged. Questions `text_<id>` ask whether a long text must stay complete or its beginning and end are enough. For each tool call there are two questions. `call_<id>`: should the call stay in the history, because knowing it was made, with its input, still matters for what the assistant does next? `result_<id>`: should its full output stay verbatim, because the assistant still needs its contents and re-running the tool would not do? Whatever is not kept is deleted permanently, but the assistant can always re-run a tool or re-read a file.";

/// Consulta ao classificador: estado, perguntas e prazo.
type Motor<'a> =
    dyn Fn(&Value, &Map<String, Value>, Duration) -> classificador::Resultado + Sync + 'a;

/// Estimativa sem tokenizador: palavra custa 1 a cada seis letras, dígito meio, outro símbolo 0,9.
fn estimar(texto: &str) -> usize {
    let (mut decimos, mut letras) = (0usize, 0usize);
    for ch in texto.chars() {
        if ch.is_ascii_alphabetic() {
            if letras.is_multiple_of(6) {
                decimos += 10;
            }
            letras += 1;
            continue;
        }
        letras = 0;
        if ch.is_ascii_digit() {
            decimos += 5;
        } else if !ch.is_whitespace() {
            decimos += 9;
        }
    }
    decimos.div_ceil(10)
}

fn inicio(t: &str, n: usize) -> &str {
    t.char_indices().nth(n).map_or(t, |(i, _)| &t[..i])
}

fn fim(t: &str, n: usize) -> &str {
    let total = t.chars().count();
    t.char_indices()
        .nth(total.saturating_sub(n))
        .map_or("", |(i, _)| &t[i..])
}

fn cortar(t: &str, n: usize) -> String {
    let c = inicio(t, n);
    if c.len() == t.len() {
        t.to_string()
    } else {
        format!("{c}…")
    }
}

fn itens<'a>(m: &'a Value, chave: &str) -> &'a [Value] {
    campo(m, chave).as_array().map_or(&[], Vec::as_slice)
}

fn texto<'a>(v: &'a Value, chave: &str) -> &'a str {
    campo(v, chave).as_str().unwrap_or("")
}

struct Chamada {
    id: String,
    uso: String,
    ferramenta: String,
    entrada: String,
    /// Mensagem em que a chamada está.
    indice: usize,
    tamanho: usize,
    erro: bool,
    fixa: bool,
}

impl Chamada {
    /// Some só a saída: a chamada guarda a quem o trabalho foi entregue.
    fn de_subagente(&self) -> bool {
        matches!(self.ferramenta.as_str(), "Agent" | "Task" | "SendMessage")
    }
}

/// Texto longo que não é do usuário. Encurtado, mantém começo e fim.
struct Longo {
    /// Mensagem e, no prompt enviado a um subagente, a chamada e o campo da entrada.
    indice: usize,
    chamada: Option<(String, &'static str)>,
    id: String,
    tamanho: usize,
    pontas: (usize, usize),
    descricao: &'static str,
}

/// Começo das mensagens `user` que o Claude Code escreve (não a pessoa).
const DA_MAQUINA: [(&str, &str, (usize, usize)); 4] = [
    (
        "Another Claude session sent a message:",
        "report from a subagent",
        (1000, 600),
    ),
    (
        "<task-notification>",
        "report from a background task",
        (1000, 600),
    ),
    (
        "[SYSTEM NOTIFICATION",
        "report from a background task",
        (1000, 600),
    ),
    (
        "Base directory for this skill:",
        "instructions of a skill, which can be loaded again",
        // Os argumentos do pedido vêm no fim.
        (300, 300),
    ),
];

fn longos(mensagens: &[Value]) -> Vec<Longo> {
    let mut lista = Vec::new();
    let mut por = |indice, chamada, id, t: &str, pontas: (usize, usize), descricao| {
        let tamanho = t.chars().count();
        // Só vale perguntar quando o corte tira pelo menos outro tanto.
        if tamanho > 2 * (pontas.0 + pontas.1) {
            lista.push(Longo {
                indice,
                chamada,
                id,
                tamanho,
                pontas,
                descricao,
            });
        }
    };
    for (i, m) in mensagens.iter().enumerate() {
        if fixa(i, mensagens.len()) {
            continue;
        }
        let t = texto(m, "text");
        if texto(m, "role") == "assistant" {
            por(
                i,
                None,
                format!("m{i}"),
                t,
                (1200, 600),
                "answer already shown to the user",
            );
        } else {
            let limpo = t
                .trim_start()
                .trim_start_matches("<system-reminder>")
                .trim_start();
            if let Some((_, d, pontas)) = DA_MAQUINA.iter().find(|(p, ..)| limpo.starts_with(p)) {
                por(i, None, format!("m{i}"), t, *pontas, d);
            }
        }
        for (n, u) in itens(m, "toolUses").iter().enumerate() {
            let chave = match texto(u, "tool") {
                "Agent" | "Task" => "prompt",
                "SendMessage" => "message",
                _ => continue,
            };
            por(
                i,
                Some((texto(u, "tool_use_id").to_string(), chave)),
                format!("p{i}_{n}"),
                texto(campo(u, "input"), chave),
                (600, 300),
                "prompt already delivered to a subagent",
            );
        }
    }
    lista
}

/// A primeira mensagem (pedido ou resumo anterior) e as mais novas não são tocadas.
fn fixa(i: usize, total: usize) -> bool {
    i == 0 || i + RECENTES >= total
}

/// A saída traz o que o usuário respondeu ou decidiu: fica inteira.
fn palavra_do_usuario(ferramenta: &str, saida: &Value) -> bool {
    let t = texto(saida, "text");
    matches!(ferramenta, "AskUserQuestion" | "ExitPlanMode")
        || (campo(saida, "isError").as_bool() == Some(true)
            && [
                "The user doesn't want",
                "the user said",
                "The user said",
                "User rejected",
            ]
            .iter()
            .any(|p| t.contains(p)))
}

/// Uma mensagem alterada é refeita só com os textos: a que tem imagem não pode ser tocada.
fn tem_imagem(m: &Value) -> bool {
    itens(m, "toolResults").iter().any(|r| {
        let guardado = campo(r, "result");
        texto(r, "text").trim().is_empty() && !guardado.is_null()
            || campo(guardado, "type").as_str() == Some("image")
            || itens(r, "result")
                .iter()
                .any(|b| campo(b, "type").as_str() == Some("image"))
    })
}

/// Chamadas com resposta, na ordem. As sem resposta ainda estão em andamento.
fn chamadas(mensagens: &[Value]) -> Vec<Chamada> {
    let mut saidas: HashMap<&str, (usize, &Value)> = HashMap::new();
    for (i, m) in mensagens.iter().enumerate() {
        for r in itens(m, "toolResults") {
            saidas.insert(texto(r, "tool_use_id"), (i, r));
        }
    }
    let mut lista = Vec::new();
    for (indice, m) in mensagens.iter().enumerate() {
        for u in itens(m, "toolUses") {
            let uso = texto(u, "tool_use_id");
            let Some((onde, saida)) = saidas.get(uso) else {
                continue;
            };
            let ferramenta = texto(u, "tool").to_string();
            lista.push(Chamada {
                id: format!("t{}", lista.len() + 1),
                uso: uso.to_string(),
                entrada: compacto(&mascarar_json(campo(u, "input"))),
                indice,
                tamanho: texto(saida, "text").chars().count(),
                erro: campo(saida, "isError").as_bool() == Some(true),
                fixa: fixa(indice, mensagens.len())
                    || fixa(*onde, mensagens.len())
                    || palavra_do_usuario(&ferramenta, saida)
                    || tem_imagem(&mensagens[*onde]),
                ferramenta,
            });
        }
    }
    lista
}

/// Uma mensagem no estado enviado ao Jev, cada vez menor conforme o nível. Com `perguntada`, há
/// uma pergunta sobre o texto dela: começo e fim ficam sempre visíveis.
fn entrada(
    i: usize,
    papel: &str,
    fala: &str,
    cs: &[&Chamada],
    nivel: usize,
    perguntada: bool,
) -> Option<Value> {
    let limite = |c: &Chamada| match nivel {
        0 => 1000,
        // O prompt enviado a um subagente também pode ser perguntado.
        1 => 200,
        _ if c.de_subagente() => 200,
        _ => 60,
    };
    let total = fala.chars().count();
    let fala = match nivel {
        _ if total == 0 => String::new(),
        0..=2 => fala.to_string(),
        3 if total <= 590 => fala.to_string(),
        3 => format!(
            "{}\n[… {} chars omitted …]\n{}",
            inicio(fala, 400),
            total - 550,
            fim(fala, 150)
        ),
        _ if perguntada && total > 300 => format!(
            "{}\n[… {} chars omitted …]\n{}",
            inicio(fala, 200),
            total - 300,
            fim(fala, 100)
        ),
        _ => format!("[… {total} chars omitted …]"),
    };
    let nota = |c: &Chamada| if c.erro { "error" } else { "ok" };
    if nivel >= 5 {
        if cs.is_empty() {
            return (nivel == 5 || perguntada)
                .then(|| json!({"i": i, "role": papel, "text": fala}));
        }
        let linhas: Vec<String> = cs
            .iter()
            .map(|c| {
                format!(
                    "{} {} {} → {} {}ch",
                    c.id,
                    c.ferramenta,
                    cortar(&c.entrada, limite(c)),
                    nota(c),
                    c.tamanho
                )
            })
            .collect();
        let linhas = linhas.join("\n");
        return Some(json!(if perguntada {
            format!("i={i} {papel}: {fala}\n{linhas}")
        } else {
            linhas
        }));
    }
    if fala.trim().is_empty() && cs.is_empty() {
        return None;
    }
    let mut e = json!({"i": i, "role": papel, "text": fala});
    if !cs.is_empty() {
        let lista: Vec<Value> = cs
            .iter()
            .map(|c| {
                json!({"id": c.id, "tool": c.ferramenta, "input": cortar(&c.entrada, limite(c)),
                       "result": format!("{}, {} chars (omitted)", nota(c), c.tamanho)})
            })
            .collect();
        e["tool_calls"] = json!(lista);
    }
    Some(e)
}

/// A conversa inteira, reduzida até caber; do mais antigo para o mais novo, com as fixas por último.
fn montar_estado(mensagens: &[Value], cs: &[Chamada], ls: &[Longo]) -> Option<(Value, usize)> {
    let falas: Vec<String> = mensagens
        .iter()
        .map(|m| mascarar(texto(m, "text")))
        .collect();
    let mut por_mensagem: Vec<Vec<&Chamada>> = vec![Vec::new(); mensagens.len()];
    for c in cs {
        por_mensagem[c.indice].push(c);
    }
    let perguntadas: HashSet<usize> = ls
        .iter()
        .filter(|l| l.chamada.is_none())
        .map(|l| l.indice)
        .collect();
    let gerar = |i: usize, nivel: usize| {
        let e = entrada(
            i,
            texto(&mensagens[i], "role"),
            &falas[i],
            &por_mensagem[i],
            nivel,
            perguntadas.contains(&i),
        );
        let custo = e.as_ref().map_or(0, |e| estimar(&compacto(e)) + 1);
        (e, custo)
    };
    let pedidos: Vec<String> = mensagens
        .iter()
        .zip(&falas)
        .filter(|(m, f)| {
            texto(m, "role") == "user" && itens(m, "toolResults").is_empty() && !f.trim().is_empty()
        })
        .map(|(_, f)| cortar(f, 500))
        .collect();
    let objetivo = pedidos[pedidos.len().saturating_sub(3)..].join("\n");
    let base = estimar(CONTEXTO) + estimar(&objetivo) + 20;
    let n = mensagens.len();
    let (antigas, novas): (Vec<usize>, Vec<usize>) = (0..n).partition(|i| !fixa(*i, n));
    let mut linhas: Vec<(Option<Value>, usize)> = (0..n).map(|i| gerar(i, 0)).collect();
    let mut total = base + linhas.iter().map(|l| l.1).sum::<usize>();
    'niveis: for nivel in 1..=6 {
        if total <= ESTADO_MAX {
            break;
        }
        // As fixas dão o contexto do que vem a seguir: no máximo, falas longas abreviadas.
        let novas = if nivel <= 3 { novas.as_slice() } else { &[] };
        for &i in antigas.iter().chain(novas) {
            let nova = gerar(i, nivel);
            total = total - linhas[i].1 + nova.1;
            linhas[i] = nova;
            if nivel >= 3 && total <= ESTADO_MAX {
                break 'niveis;
            }
        }
    }
    if total > ESTADO_MAX {
        return None;
    }
    let historia: Vec<Value> = linhas.into_iter().filter_map(|l| l.0).collect();
    Some((
        json!({"context": CONTEXTO, "goal": objetivo, "history": historia}),
        total,
    ))
}

fn perguntas(c: &Chamada) -> Vec<(String, Value)> {
    let mut p = vec![(
        format!("result_{}", c.id),
        json!({"type": "noul", "instructions": format!(
            "The full output of tool call {} ({}, {} chars) should stay in the history verbatim",
            c.id, c.ferramenta, c.tamanho)}),
    )];
    if !c.de_subagente() {
        p.push((
            format!("call_{}", c.id),
            json!({"type": "noul", "instructions": format!(
                "Tool call {} ({}) should stay in the history", c.id, c.ferramenta)}),
        ));
    }
    p
}

fn pergunta_do_texto(l: &Longo) -> (String, Value) {
    (
        format!("text_{}", l.id),
        json!({"type": "noul", "instructions": format!(
            "The {} in history entry i={} ({} chars) should stay complete: its beginning and end alone would not be enough for what the assistant does next",
            l.descricao, l.indice, l.tamanho)}),
    )
}

/// Respostas de todos os lotes e a última falha, se algum ficou sem. Um lote que falha duas vezes fica sem resposta (nada dele sai).
fn consultar(
    motor: &Motor<'_>,
    estado: &Value,
    lotes: &[Map<String, Value>],
    comeco: Instant,
) -> Result<(Map<String, Value>, Option<String>), String> {
    let proximo = AtomicUsize::new(0);
    let tudo = Mutex::new((Map::new(), None::<String>));
    std::thread::scope(|s| {
        for _ in 0..lotes.len().min(PARALELOS) {
            s.spawn(|| loop {
                let Some(lote) = lotes.get(proximo.fetch_add(1, Ordering::Relaxed)) else {
                    return;
                };
                for tentativa in 0..2 {
                    let resta = PRAZO.saturating_sub(comeco.elapsed());
                    if resta.is_zero() {
                        return;
                    }
                    let r = motor(estado, lote, resta);
                    let Ok(mut t) = tudo.lock() else { return };
                    match r {
                        Ok((respostas, _)) => {
                            t.0.extend(respostas);
                            break;
                        }
                        Err(classificador::Erro::Falha(m)) if tentativa == 1 => t.1 = Some(m),
                        Err(classificador::Erro::Interno(m)) => {
                            t.1 = Some(m.into());
                            break;
                        }
                        Err(_) => {}
                    }
                }
            });
        }
    });
    let (respostas, erro) = tudo.into_inner().map_err(|_| "erro_interno".to_string())?;
    if respostas.is_empty() {
        return Err(erro.unwrap_or_else(|| "sem_resposta".into()));
    }
    Ok((respostas, erro))
}

#[derive(Clone, Copy, PartialEq)]
enum Acao {
    TirarSaida,
    TirarChamada,
}

fn decidir(cs: &[Chamada], respostas: &Map<String, Value>) -> HashMap<String, Acao> {
    let nota = |k: String| respostas.get(&k).and_then(|r| numero(campo(r, "noul")));
    cs.iter()
        .filter(|c| !c.fixa)
        .filter_map(|c| {
            // Sem resposta, fica: só sai o que o Jev dispensou.
            if nota(format!("result_{}", c.id))? >= MANTER_MIN {
                return None;
            }
            let fica =
                c.de_subagente() || nota(format!("call_{}", c.id)).is_none_or(|n| n >= MANTER_MIN);
            Some((
                c.uso.clone(),
                if fica {
                    Acao::TirarSaida
                } else {
                    Acao::TirarChamada
                },
            ))
        })
        .collect()
}

/// Começo e fim do texto, com uma nota do que saiu.
fn encurtar(t: &str, pontas: (usize, usize), nota: &str) -> String {
    let total = t.chars().count();
    let cauda = if pontas.1 > 0 { fim(t, pontas.1) } else { "" };
    let resto = total.saturating_sub(pontas.0 + pontas.1);
    if resto <= 120 {
        return t.to_string();
    }
    let mut s = format!(
        "{}\n[roteador: {resto} caracteres removidos na compactação{nota}]",
        inicio(t, pontas.0)
    );
    if !cauda.is_empty() {
        s.push('\n');
        s.push_str(cauda);
    }
    s
}

/// A conversa depois das decisões: a mensagem intacta vira o seu índice (a ponte devolve o objeto
/// do próprio Claude Code); a alterada vai refeita, sem o `handle`; a que ficou vazia sai.
fn aplicar(
    mensagens: &[Value],
    cs: &[Chamada],
    acoes: &HashMap<String, Acao>,
    cortes: &[&Longo],
) -> Vec<Value> {
    let subagentes: Vec<&str> = cs
        .iter()
        .filter(|c| c.de_subagente())
        .map(|c| c.uso.as_str())
        .collect();
    let mut saida = Vec::new();
    for (i, m) in mensagens.iter().enumerate() {
        let mut nova = m.clone();
        let mut mudou = false;
        for l in cortes.iter().filter(|l| l.indice == i) {
            let alvo = match &l.chamada {
                None => nova.get_mut("text"),
                Some((uso, chave)) => nova
                    .get_mut("toolUses")
                    .and_then(Value::as_array_mut)
                    .and_then(|us| us.iter_mut().find(|u| texto(u, "tool_use_id") == uso))
                    .and_then(|u| u.get_mut("input")?.get_mut(*chave)),
            };
            if let Some(v) = alvo {
                *v = json!(encurtar(v.as_str().unwrap_or(""), l.pontas, ""));
                mudou = true;
            }
        }
        for lista in ["toolUses", "toolResults"] {
            let Some(l) = nova.get_mut(lista).and_then(Value::as_array_mut) else {
                continue;
            };
            let antes = l.len();
            l.retain(|x| acoes.get(texto(x, "tool_use_id")) != Some(&Acao::TirarChamada));
            mudou |= l.len() != antes;
            for x in l {
                let uso = texto(x, "tool_use_id");
                if acoes.get(uso) != Some(&Acao::TirarSaida) {
                    continue;
                }
                let curto = encurtar(
                    texto(x, "text"),
                    // O `agentId` vem no fim da saída de um subagente.
                    (PONTA, if subagentes.contains(&uso) { PONTA } else { 0 }),
                    "; rode a ferramenta de novo se precisar",
                );
                if curto == texto(x, "text") {
                    continue;
                }
                if let Some(o) = x.as_object_mut() {
                    o.insert("text".into(), json!(curto));
                    // Cópia integral da saída guardada pela ferramenta.
                    o.shift_remove("result");
                    mudou = true;
                }
            }
        }
        if !mudou {
            saida.push(json!(i));
        } else if !(texto(&nova, "text").trim().is_empty()
            && itens(&nova, "toolUses").is_empty()
            && itens(&nova, "toolResults").is_empty())
        {
            if let Some(o) = nova.as_object_mut() {
                o.shift_remove("handle");
                if itens(m, "toolResults").len()
                    != itens(&Value::Object(o.clone()), "toolResults").len()
                    && o.get("toolResults")
                        .and_then(Value::as_array)
                        .is_some_and(Vec::is_empty)
                {
                    o.shift_remove("toolResults");
                }
            }
            saida.push(nova);
        }
    }
    saida
}

fn tokens_de(m: &Value) -> usize {
    estimar(texto(m, "text"))
        + itens(m, "toolUses")
            .iter()
            .map(|u| estimar(&compacto(campo(u, "input"))))
            .sum::<usize>()
        + itens(m, "toolResults")
            .iter()
            .map(|r| estimar(texto(r, "text")))
            .sum::<usize>()
}

/// Devolve as mensagens novas e os números, ou o motivo de deixar com o resumo do Claude Code.
fn compactar(
    mensagens: &[Value],
    motor: &Motor<'_>,
    comeco: Instant,
) -> (Result<Vec<Value>, String>, Value) {
    let antes: usize = mensagens.iter().map(tokens_de).sum();
    let mut numeros = json!({"mensagens": mensagens.len(), "tokens_antes": antes});
    let cs = chamadas(mensagens);
    let candidatas: Vec<&Chamada> = cs.iter().filter(|c| !c.fixa).collect();
    numeros["chamadas"] = json!(candidatas.len());
    let ls = longos(mensagens);
    numeros["textos"] = json!(ls.len());
    if candidatas.is_empty() && ls.is_empty() {
        return (Err("nada_a_tirar".into()), numeros);
    }
    let Some((estado, custo)) = montar_estado(mensagens, &cs, &ls) else {
        return (Err("historico_grande".into()), numeros);
    };
    let vaga = PEDIDO_MAX.saturating_sub(custo + 20);
    let (mut lotes, mut lote, mut soma) = (Vec::new(), Map::new(), 0);
    let todas = candidatas
        .into_iter()
        .map(perguntas)
        .chain(ls.iter().map(|l| vec![pergunta_do_texto(l)]));
    for p in todas {
        let n: usize = p
            .iter()
            .map(|(k, v)| estimar(k) + estimar(&compacto(v)) + 3)
            .sum();
        if soma + n > vaga && !lote.is_empty() {
            lotes.push(std::mem::take(&mut lote));
            soma = 0;
        }
        lote.extend(p);
        soma += n;
    }
    lotes.push(lote);
    numeros["pedidos"] = json!(lotes.len());
    let respostas = match consultar(motor, &estado, &lotes, comeco) {
        Ok((r, falha)) => {
            if let Some(f) = falha {
                numeros["falha_parcial"] = json!(f);
            }
            r
        }
        Err(m) => return (Err(m), numeros),
    };
    let acoes = decidir(&cs, &respostas);
    let cortes: Vec<&Longo> = ls
        .iter()
        .filter(|l| {
            respostas
                .get(&format!("text_{}", l.id))
                .and_then(|r| numero(campo(r, "noul")))
                .is_some_and(|n| n < MANTER_MIN)
        })
        .collect();
    let novas = aplicar(mensagens, &cs, &acoes, &cortes);
    let depois: usize = novas
        .iter()
        .map(|m| match m.as_u64() {
            Some(i) => tokens_de(&mensagens[i as usize]),
            None => tokens_de(m),
        })
        .sum();
    let contar = |a: Acao| acoes.values().filter(|x| **x == a).count();
    numeros["tokens_depois"] = json!(depois);
    numeros["saidas_encurtadas"] = json!(contar(Acao::TirarSaida));
    numeros["textos_encurtados"] = json!(cortes.len());
    numeros["chamadas_removidas"] = json!(contar(Acao::TirarChamada));
    if (depois as f64) > (antes as f64) * (1.0 - REDUCAO_MIN) || depois > ALVO.max(antes / 3) {
        return (Err("reducao_pequena".into()), numeros);
    }
    (Ok(novas), numeros)
}

/// `roteador compactar`: evento no stdin, resposta no stdout. Qualquer falha deixa com o Claude Code.
pub fn comando(c: &Caminhos, evento: &Value) -> i32 {
    let comeco = Instant::now();
    // Sem arquivo valem os padrões. Um arquivo quebrado pode ter pedido para nada sair da máquina:
    // na dúvida, fica com o Claude Code.
    let mut config = match roteador::carregar_config(c) {
        Ok(cfg) => cfg,
        Err(_) if c.config.is_none() => json!({}),
        Err(_) => {
            println!("{}", json!({"motivo": "configuracao_invalida"}));
            return 0;
        }
    };
    let modo = status::ler_modo(c, &config);
    if modo == "off" || !economia::usa_jev(c, &config) {
        println!("{}", json!({"motivo": "desligado"}));
        return 0;
    }
    if let Some(o) = config.as_object_mut() {
        o.entry("arquivos_env")
            .or_insert_with(|| json!(segredos::arquivos(c)));
    }
    let motor = |e: &Value, p: &Map<String, Value>, d: Duration| {
        classificador::escolher(&config).classificar(e, p, d)
    };
    let (resultado, mut numeros) = compactar(itens(evento, "messages"), &motor, comeco);
    let ms = comeco.elapsed().as_millis() as u64;
    let (saida, motivo) = match resultado {
        // A sombra só registra a decisão: a conversa segue para o Claude Code.
        Ok(_) if modo == "sombra" => (json!({"motivo": "sombra"}), json!("sombra")),
        Ok(m) => {
            let aviso = format!(
                "compactado pelo Jev, sem resumo: ~{} → ~{} tokens de conversa em {ms} ms",
                campo(&numeros, "tokens_antes"),
                campo(&numeros, "tokens_depois")
            );
            (json!({"mensagens": m, "aviso": aviso}), Value::Null)
        }
        Err(m) => (json!({"motivo": m}), json!(m)),
    };
    if let Some(n) = numeros.as_object_mut() {
        n.insert("horario".into(), json!(escrever_iso(agora())));
        n.insert("modo".into(), json!(modo));
        n.insert("gatilho".into(), campo(evento, "trigger").clone());
        n.insert(
            "subagente".into(),
            json!(!campo(evento, "agentId").is_null()),
        );
        n.insert("motivo_do_resumo".into(), motivo);
        n.insert("ms".into(), json!(ms));
    }
    // Só onde o roteador já guarda estado; a compactação não cria pasta em projeto alheio.
    if c.estado.is_dir() {
        let _ = acrescentar_jsonl(&c.estado.join("compactacoes.jsonl"), &numeros, LOG_MAX);
    }
    println!("{}", compacto(&saida));
    0
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod testes {
    use super::*;

    /// Conversa com `n` leituras grandes e um subagente.
    fn conversa(n: usize) -> Vec<Value> {
        let mut m = vec![
            json!({"role": "user", "text": "conserte o teste", "toolUses": [], "handle": "h0"}),
        ];
        let mut par = |id: &str, ferramenta: &str, saida: String| {
            m.push(json!({"role": "assistant", "text": "", "handle": format!("a{id}"), "toolUses":
                [{"tool_use_id": id, "tool": ferramenta, "input": {"x": format!("api_key={}", "s3cr3t0valor99")}, "text": saida, "result": {"grande": 1}}]}));
            m.push(
                json!({"role": "user", "text": "", "handle": format!("u{id}"), "toolUses": [],
                "toolResults": [{"tool_use_id": id, "text": saida, "isError": false}]}),
            );
        };
        par(
            "ag",
            "Agent",
            format!("{}agentId: abc123", "relatório ".repeat(3000)),
        );
        par("pg", "AskUserQuestion", "use a opção B ".repeat(100));
        for i in 0..n {
            par(&format!("r{i}"), "Read", "linha de código ".repeat(2000));
        }
        for i in 0..RECENTES {
            m.push(json!({"role": "assistant", "text": format!("fim {i}"), "toolUses": [], "handle": format!("f{i}")}));
        }
        m
    }

    fn responde(
        valor: f64,
    ) -> impl Fn(&Value, &Map<String, Value>, Duration) -> classificador::Resultado {
        move |_, p, _| {
            let r = p
                .keys()
                .map(|k| (k.clone(), json!({"noul": valor})))
                .collect();
            Ok((r, json!(1)))
        }
    }

    #[test]
    fn tira_o_dispensado_e_preserva_o_resto() {
        let m = conversa(30);
        let (r, n) = compactar(&m, &responde(0.1), Instant::now());
        let novas = r.unwrap();
        let bruto = json!(novas).to_string();
        assert!(
            !bruto.contains("\"Read\"") && !bruto.contains("handle"),
            "{n}"
        );
        // Subagente: chamada e `agentId` ficam, sem a cópia integral da saída.
        assert!(bruto.contains("\"Agent\"") && bruto.contains("agentId: abc123"));
        assert!(!bruto.contains("grande"));
        // Pergunta ao usuário e mensagens fixas voltam pelo índice.
        for i in [0, 3, 4, m.len() - 1] {
            assert!(novas.contains(&json!(i)), "{i}");
        }
        // Toda saída que ficou tem a sua chamada.
        let ids = |lista: &str| -> Vec<String> {
            let mut v: Vec<String> = novas
                .iter()
                .map(|x| x.as_u64().map_or(x, |i| &m[i as usize]))
                .flat_map(|x| {
                    itens(x, lista)
                        .iter()
                        .map(|u| texto(u, "tool_use_id").to_string())
                })
                .collect();
            v.sort();
            v
        };
        assert_eq!(ids("toolUses"), ids("toolResults"));
    }

    #[test]
    fn sessao_coordenadora_encurta_relatorios_e_nao_toca_no_usuario() {
        let grande = "detalhe do relatório ".repeat(3000);
        let pedido = format!("meu pedido longo {}", "importante ".repeat(1000));
        let mut m = vec![json!({"role": "user", "text": "oi", "toolUses": []})];
        for _ in 0..8 {
            m.push(json!({"role": "user", "toolUses": [], "text":
                format!("Another Claude session sent a message:\n<agent-message from=\"a1\">\n{grande} FIM")}));
        }
        m.push(json!({"role": "user", "text": pedido, "toolUses": []}));
        m.push(json!({"role": "assistant", "text": "", "toolUses": [{"tool_use_id": "x", "tool": "Agent",
            "input": {"prompt": grande, "model": "opus"}, "text": "ok"}]}));
        m.push(
            json!({"role": "user", "text": "", "toolUses": [], "toolResults":
            [{"tool_use_id": "x", "text": "ok", "isError": false}]}),
        );
        for _ in 0..RECENTES {
            m.push(json!({"role": "assistant", "text": grande, "toolUses": []}));
        }
        let (r, n) = compactar(&m, &responde(0.1), Instant::now());
        // As 6 mais novas são fixas e grandes: aqui importa o conteúdo, não o alvo.
        let cs = chamadas(&m);
        let ls = longos(&m);
        assert_eq!(ls.len(), 9, "{n} {}", r.is_ok());
        let novas = aplicar(&m, &cs, &HashMap::new(), &ls.iter().collect::<Vec<_>>());
        assert!(novas.contains(&json!(9)), "o pedido do usuário mudou");
        let t = texto(&novas[1], "text");
        assert!(t.contains("from=\"a1\"") && t.ends_with("FIM") && t.chars().count() < 1800);
        let prompt = &novas[10]["toolUses"][0]["input"];
        assert_eq!(prompt["model"], "opus");
        assert!(texto(prompt, "prompt").chars().count() < 1100);
    }

    #[test]
    fn decisao_do_usuario_e_imagem_ficam() {
        let grande = "x ".repeat(5000);
        let mut m = vec![json!({"role": "user", "text": "oi", "toolUses": []})];
        for (id, ferramenta, saidas) in [
            (
                "p",
                "ExitPlanMode",
                json!([{"tool_use_id": "p", "text": grande}]),
            ),
            (
                "e",
                "Edit",
                json!([{"tool_use_id": "e", "isError": true,
                "text": format!("The user doesn't want to proceed. The user said: use a B {grande}")}]),
            ),
            (
                "b",
                "Bash",
                json!([{"tool_use_id": "b", "text": grande},
                {"tool_use_id": "i", "text": "", "result": {"type": "image"}}]),
            ),
            ("r", "Read", json!([{"tool_use_id": "r", "text": grande}])),
        ] {
            m.push(json!({"role": "assistant", "text": "", "toolUses":
                [{"tool_use_id": id, "tool": ferramenta, "input": {}}]}));
            m.push(json!({"role": "user", "text": "", "toolUses": [], "toolResults": saidas}));
        }
        for _ in 0..RECENTES {
            m.push(json!({"role": "assistant", "text": "fim", "toolUses": []}));
        }
        let livres: Vec<String> = chamadas(&m)
            .into_iter()
            .filter(|c| !c.fixa)
            .map(|c| c.uso)
            .collect();
        assert_eq!(livres, ["r"]);
    }

    #[test]
    fn texto_perguntado_aparece_no_estado() {
        let mut m = conversa(300);
        for i in 0..20 {
            m.insert(1, json!({"role": "user", "toolUses": [], "text": format!(
                "Another Claude session sent a message: RELATORIO-{i} {}", "detalhe ".repeat(3000))}));
        }
        let ls = longos(&m);
        assert_eq!(ls.len(), 20);
        let bruto = compacto(&montar_estado(&m, &chamadas(&m), &ls).unwrap().0);
        for i in 0..20 {
            assert!(bruto.contains(&format!("RELATORIO-{i} ")), "{i}");
        }
    }

    #[test]
    fn recusa_quando_nao_compensa() {
        let m = conversa(30);
        let alto = compactar(&m, &responde(0.9), Instant::now()).0;
        assert_eq!(alto, Err("reducao_pequena".into()));
        let falha = |_: &Value, _: &Map<String, Value>, _: Duration| {
            Err(classificador::Erro::Falha("timeout".into()))
        };
        assert_eq!(
            compactar(&m, &falha, Instant::now()).0,
            Err("timeout".into())
        );
        let so_texto = [json!({"role": "user", "text": "oi", "toolUses": []})];
        assert_eq!(
            compactar(&so_texto, &responde(0.1), Instant::now()).0,
            Err("nada_a_tirar".into())
        );
    }

    #[test]
    fn estado_cabe_e_vai_mascarado() {
        let mut m = conversa(400);
        m.insert(
            1,
            json!({"role": "assistant", "text": "explicação longa ".repeat(9000), "toolUses": []}),
        );
        let cs = chamadas(&m);
        let (estado, custo) = montar_estado(&m, &cs, &longos(&m)).unwrap();
        assert!(custo <= ESTADO_MAX);
        let bruto = compacto(&estado);
        assert!(!bruto.contains("s3cr3t0valor99"), "segredo no estado");
        assert!(bruto.contains("t402 Read") || bruto.contains("\"t402\""));
        // Todo pedido cabe no limite do Jev.
        let maior = Mutex::new(0);
        let mede = |e: &Value, p: &Map<String, Value>, _: Duration| {
            let n = estimar(&compacto(e)) + estimar(&compacto(&json!(p)));
            let mut g = maior.lock().unwrap();
            *g = n.max(*g);
            Ok((
                p.keys()
                    .map(|k| (k.clone(), json!({"noul": 0.0})))
                    .collect(),
                json!(1),
            ))
        };
        assert!(compactar(&m, &mede, Instant::now()).0.is_ok());
        assert!(*maior.lock().unwrap() <= PEDIDO_MAX + 500, "{maior:?}");
    }
}
