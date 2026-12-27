//! Acompanhamento dos subagentes: o que cada um está fazendo, lido da transcrição dele.
//!
//! Serve ao comando `subagentes`, aos recados que o verificador manda à sessão principal
//! (parada por limite e andamento periódico) e à guarda de um agente por worktree. A
//! transcrição é a única fonte que existe para todos: o subagente que para por limite não
//! entrega relatório, só deixa a linha do erro no fim do arquivo.

use crate::armazem::ler_json;
use crate::caminhos::Caminhos;
use crate::continuidade::{
    cauda, curto, de_iso, em_turno, fechar_turno_de_recado, minutos, processo_vivo, proj, resumo,
    retomada_em_fork, Continuidade,
};
use crate::relogio::{agora, hora_local, reset_do_texto};
use crate::verificador::pid_de;
use crate::{execucao, tarefas};
use roteador_nucleo::json::{campo, lista_mut, objeto_mut, texto_simples, verdadeiro};
use roteador_nucleo::mascarar::mascarar;
use roteador_nucleo::tempo::escrever_iso;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const CAUDA_BYTES: u64 = 262_144;
/// Subagente mais antigo que isto não entra em lista nenhuma.
const JANELA_S: i64 = 86_400;
/// Sem nada escrito por este tempo, e sem ferramenta em curso, não está mais trabalhando.
const SILENCIO_S: i64 = 15 * 60;
/// Uma ferramenta em curso (build, teste) pode ficar calada por mais tempo.
const FERRAMENTA_S: i64 = 2 * 3600;
/// Texto sem ferramenta depois: ou é a resposta final, ou a ferramenta ainda vai ser escrita.
const TEXTO_FINAL_S: i64 = 120;
/// Prazo para a sessão acordada aparecer trabalhando na continuação que recebeu.
const CONTINUACAO_S: i64 = 10 * 60;
const PARCIAL: usize = 1500;
/// Depois de um fork com relatório: o mesmo aviso em todo lugar que fala do subagente.
const JA_TRATADO: &str = "a retomada automática já tratou dele; confira o relatório dela antes de \
                          retomar com SendMessage, sem abrir outro";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Situacao {
    Ativo,
    Limite,
    Falhou,
    /// Parou de escrever sem entregar: processo morto ou travado.
    Calado,
    Terminou,
}

impl Situacao {
    fn rotulo(self) -> &'static str {
        match self {
            Situacao::Ativo => "trabalhando",
            Situacao::Limite => "parado por limite",
            Situacao::Falhou => "parado por erro",
            Situacao::Calado => "sem atividade, não entregou",
            Situacao::Terminou => "terminou",
        }
    }
}

/// Um subagente (ou a conversa principal, em [`ocupantes`]).
#[derive(Clone, Debug)]
pub struct Agente {
    pub id: String,
    pub tipo: String,
    pub descricao: String,
    pub sessao: String,
    pub situacao: Situacao,
    /// Última escrita na transcrição.
    pub atividade: i64,
    pub passo: String,
    pub texto: String,
    pub worktree: Option<PathBuf>,
    pub reset: Option<i64>,
    pub transcript: PathBuf,
    /// Chamada de `Agent` que o lançou; vazio se desconhecida.
    pub chamada: String,
    /// Retomada em fork que assumiu o trabalho dele: `Some(true)` se ela ainda roda.
    pub no_fork: Option<bool>,
    /// Nome dado no lançamento, que o `SendMessage` também aceita; vazio se não houve.
    pub nome: String,
    /// `subagentes encerrar`: outra sessão já concluiu o trabalho dele.
    pub encerrado: bool,
}

/// Sessão com processo vivo.
pub struct Viva {
    pub sid: String,
    pub cwd: String,
}

/// Raiz do repositório ou worktree que contém `caminho`.
fn raiz_git(caminho: &Path) -> Option<PathBuf> {
    caminho
        .ancestors()
        .find(|p| p.join(".git").exists())
        .map(crate::caminhos::real)
}

/// Worktree ligado (`git worktree add`): nele, `.git` é um arquivo.
fn ligado(raiz: &Path) -> bool {
    raiz.join(".git").is_file()
}

fn regex(padrao: &str) -> Option<regex::Regex> {
    regex::Regex::new(padrao).ok()
}

/// Worktree em que a ferramenta mexe: o arquivo gravado, ou o `cd`/`-C` do comando.
fn worktree_da_ferramenta(uso: &Value, no_comando: Option<&regex::Regex>) -> Option<PathBuf> {
    let entrada = campo(uso, "input");
    match campo(uso, "name").as_str()? {
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            let arq = campo(entrada, "file_path")
                .as_str()
                .or_else(|| campo(entrada, "notebook_path").as_str())?;
            raiz_git(Path::new(arq))
        }
        // Ler o repositório principal não o ocupa; num worktree ligado, `cd` é trabalho nele.
        "Bash" => no_comando?
            .captures_iter(campo(entrada, "command").as_str()?)
            .filter_map(|c| c.get(1).and_then(|m| raiz_git(Path::new(m.as_str()))))
            .find(|r| ligado(r)),
        _ => None,
    }
}

fn passo_da_ferramenta(uso: &Value) -> String {
    let entrada = campo(uso, "input");
    let detalhe = [
        "description",
        "file_path",
        "command",
        "pattern",
        "query",
        "url",
    ]
    .iter()
    .find_map(|k| campo(entrada, k).as_str().filter(|v| !v.is_empty()))
    .unwrap_or("");
    let nome = campo(uso, "name").as_str().unwrap_or("?");
    resumo(&mascarar(&format!("{nome}: {detalhe}")), 140)
}

/// Lê o fim da transcrição e diz em que pé está quem a escreve.
pub fn analisar(transcript: &Path, id: &str, sessao: &str) -> Option<Agente> {
    let atividade = fs::metadata(transcript)
        .and_then(|m| m.modified())
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs() as i64;
    let no_comando = regex(r#"(?:\bcd|\s-C)\s+["']?(/[^\s"';&|)]+)"#);
    let mut a = Agente {
        id: id.to_string(),
        tipo: String::new(),
        descricao: String::new(),
        sessao: sessao.to_string(),
        situacao: Situacao::Terminou,
        atividade,
        passo: String::new(),
        texto: String::new(),
        worktree: None,
        reset: None,
        transcript: transcript.to_path_buf(),
        chamada: String::new(),
        no_fork: None,
        nome: String::new(),
        encerrado: false,
    };
    let calado = agora() - atividade;
    let mut entregou = false;
    for linha in cauda(&transcript.to_string_lossy(), CAUDA_BYTES) {
        let Ok(v) = serde_json::from_str::<Value>(&linha) else {
            continue;
        };
        let conteudo = campo(campo(&v, "message"), "content");
        let blocos = conteudo.as_array().map(Vec::as_slice).unwrap_or_default();
        let texto = blocos
            .iter()
            .filter_map(|b| campo(b, "text").as_str())
            .chain(conteudo.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        match campo(&v, "type").as_str() {
            Some("assistant") if verdadeiro(campo(&v, "isApiErrorMessage")) => {
                let limite = campo(&v, "error").as_str() == Some("rate_limit");
                a.situacao = if limite {
                    Situacao::Limite
                } else {
                    Situacao::Falhou
                };
                // A hora do erro, não a do arquivo: metadados gravados depois mudam o arquivo.
                a.atividade = de_iso(campo(&v, "timestamp")).unwrap_or(atividade);
                a.reset = reset_do_texto(&texto, a.atividade);
            }
            Some("assistant") => {
                // Voltou a escrever depois do erro: a hora dele não vale mais.
                a.atividade = atividade;
                a.reset = None;
                if !texto.trim().is_empty() {
                    a.texto = texto;
                    a.situacao = if calado < TEXTO_FINAL_S {
                        Situacao::Ativo
                    } else {
                        Situacao::Terminou
                    };
                } else {
                    a.situacao = ativo_ate(calado, SILENCIO_S);
                }
                for uso in blocos
                    .iter()
                    .filter(|b| campo(b, "type").as_str() == Some("tool_use"))
                {
                    entregou = campo(uso, "name").as_str() == Some("SubagentHandback");
                    a.situacao = ativo_ate(calado, FERRAMENTA_S);
                    a.passo = passo_da_ferramenta(uso);
                    if let Some(w) = worktree_da_ferramenta(uso, no_comando.as_ref()) {
                        a.worktree = Some(w);
                    }
                }
                if entregou {
                    a.situacao = Situacao::Terminou;
                }
            }
            Some("user") => {
                a.atividade = atividade;
                a.reset = None;
                let retorno = blocos
                    .iter()
                    .any(|b| campo(b, "type").as_str() == Some("tool_result"));
                // Mensagem nova depois da entrega (SendMessage): voltou a trabalhar.
                entregou = entregou && retorno;
                a.situacao = if entregou || texto.starts_with("[Request interrupted") {
                    Situacao::Terminou
                } else {
                    ativo_ate(calado, SILENCIO_S)
                };
            }
            _ => {}
        }
    }
    Some(a)
}

fn ativo_ate(calado: i64, prazo: i64) -> Situacao {
    if calado < prazo {
        Situacao::Ativo
    } else {
        Situacao::Calado
    }
}

/// No Remote Control, a transcrição é um espelho em `<sid>/remote-control/<sid>.jsonl`, sem os
/// metadados dos subagentes; a pasta completa é a `<sid>/subagents`.
fn pasta_dos_subagentes(transcript: &Path) -> PathBuf {
    transcript
        .parent()
        .filter(|p| p.file_name().is_some_and(|n| n == "remote-control"))
        .and_then(Path::parent)
        .map(|p| p.join("subagents"))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| transcript.with_extension("").join("subagents"))
}

/// Subagentes da sessão com atividade no último dia, do mais recente ao mais antigo.
pub fn da_sessao(transcript: &Path, sid: &str) -> Vec<Agente> {
    let pasta = pasta_dos_subagentes(transcript);
    let mut lista: Vec<Agente> = fs::read_dir(pasta)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let caminho = e.path();
            let nome = caminho.file_name()?.to_str()?;
            let id = nome.strip_prefix("agent-")?.strip_suffix(".jsonl")?;
            let mudou = e.metadata().ok()?.modified().ok()?;
            let mudou = mudou.duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
            if agora() - mudou > JANELA_S {
                return None;
            }
            let mut a = analisar(&caminho, id, sid)?;
            let meta = ler_json(&caminho.with_extension("meta.json")).unwrap_or(Value::Null);
            a.tipo = campo(&meta, "agentType")
                .as_str()
                .unwrap_or("?")
                .to_string();
            a.chamada = campo(&meta, "toolUseId").as_str().unwrap_or("").to_string();
            a.nome = campo(&meta, "name").as_str().unwrap_or("").to_string();
            a.descricao = campo(&meta, "description")
                .as_str()
                .unwrap_or("")
                .to_string();
            Some(a)
        })
        .collect();
    lista.sort_by_key(|a| std::cmp::Reverse(a.atividade));
    lista
}

/// Transcrição da sessão: a do estado ou, sem registro, a que existir em `projects/`.
fn transcricao(c: &Caminhos, estado: &Map<String, Value>, sid: &str) -> Option<PathBuf> {
    let guardada = estado
        .get("sessoes")
        .and_then(|s| s.get(sid))
        .and_then(|s| campo(s, "transcript").as_str())
        .filter(|t| !t.is_empty());
    if let Some(t) = guardada {
        return Some(PathBuf::from(t));
    }
    fs::read_dir(c.claude_usuario.join("projects"))
        .ok()?
        .flatten()
        .map(|e| e.path().join(format!("{sid}.jsonl")))
        .find(|p| p.is_file())
}

fn ids_dos_forks(estado: &Map<String, Value>, sid: &str) -> Vec<String> {
    estado
        .get("sessoes")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, s)| campo(s, "origem").as_str() == Some(sid))
        .map(|(k, _)| k.clone())
        .collect()
}

/// Worktrees que o lançamento de `a` reservou.
fn reservas_de(reservas: Option<&Vec<Value>>, a: &Agente) -> Vec<PathBuf> {
    reservas
        .into_iter()
        .flatten()
        .filter(|r| da_chamada(r, a))
        .filter_map(|r| campo(r, "raiz").as_str().map(PathBuf::from))
        .collect()
}

/// Início da última retomada de `sid`, se ela foi em fork.
fn inicio_do_fork(estado: &Map<String, Value>, sid: &str) -> Option<i64> {
    let s = campo(estado.get("sessoes")?, sid);
    verdadeiro(campo(s, "retomada_fork"))
        .then(|| de_iso(campo(s, "retomada_iniciada_em")))
        .flatten()
}

/// O relatório da última retomada em fork de `sid` chegou à fila? `None` se quem a iniciou foi uma
/// versão que não registrava isso.
fn fork_deixou_relatorio(estado: &Map<String, Value>, sid: &str) -> Option<bool> {
    inicio_do_fork(estado, sid)?;
    campo(campo(estado.get("sessoes")?, sid), "retomada_relatorio").as_bool()
}

/// A reserva `r` é do lançamento de `a`, ou de uma mensagem a ele?
fn da_chamada(r: &Value, a: &Agente) -> bool {
    campo(r, "agente").as_str() == Some(&a.id)
        || (!a.chamada.is_empty() && campo(r, "chamada").as_str() == Some(&a.chamada))
}

/// Reserva de quem foi chamado há pouco e ainda não escreveu na transcrição. Depois disso, ou se
/// a chamada não vingou, quem responde é a situação do agente.
fn aguardando(r: &Value, agentes: &[Agente]) -> bool {
    let Some(em) = de_iso(campo(r, "em")) else {
        return false;
    };
    let chamado = agentes.iter().find(|a| da_chamada(r, a));
    (0..TEXTO_FINAL_S).contains(&(agora() - em))
        && chamado.is_none_or(|a| !campo(r, "agente").is_null() && a.atividade <= em)
}

/// Worktrees que o pedido cita, por caminho absoluto ou relativo a `pasta`. Interpretar em texto
/// livre se é para mexer ou não falha nos dois sentidos, então citar basta. Sem nenhum citado,
/// vale o da própria `pasta`, que o subagente herda. Fica de fora só o declarado na linha
/// `somente leitura: <caminho>`.
fn worktrees_citados(texto: &str, pasta: &Path) -> Vec<PathBuf> {
    let (Some(absoluto), Some(relativo), Some(leitura)) = (
        regex(r#"(?:[A-Za-z]:[\\/]|/)[^\s`"'<>|*?,;()\[\]]+"#),
        regex(r#"(?:^|[\s`"'(\[=])((?:\.{1,2}|[\w.-]+)[\\/][^\s`"'<>|*?,;()\[\]]*)"#),
        regex(r"(?i)^[\s>*-]*somente leitura\s*:"),
    ) else {
        return Vec::new();
    };
    let aqui = raiz_git(pasta);
    let limpo = |c: &str| c.trim_end_matches(['.', ':', '!']).to_string();
    let mut citados = Vec::new();
    let mut so_leitura = Vec::new();
    for linha in texto.lines() {
        let destino = if leitura.is_match(linha) {
            &mut so_leitura
        } else {
            &mut citados
        };
        let absolutos = absoluto
            .find_iter(linha)
            .filter_map(|m| raiz_git(Path::new(&limpo(m.as_str()))));
        let relativos = relativo
            .captures_iter(linha)
            .filter_map(|c| c.get(1))
            .filter_map(|m| {
                let caminho = pasta.join(limpo(m.as_str()));
                // "e/ou" também parece caminho: na própria pasta, só conta o que existe.
                raiz_git(&caminho).filter(|r| aqui.as_ref() != Some(r) || caminho.exists())
            });
        destino.extend(absolutos.chain(relativos).filter(|r| ligado(r)));
    }
    if citados.is_empty() {
        citados.extend(aqui.filter(|r| ligado(r)));
    }
    citados.sort();
    citados.dedup();
    citados.retain(|r| !so_leitura.contains(r));
    citados
}

/// Completa os subagentes com o que só o estado sabe: o nome do lançamento e o encerramento.
/// Quem voltou a escrever depois de encerrado foi retomado de propósito e conta de novo.
fn completar(estado: &Map<String, Value>, agentes: &mut [Agente]) {
    let encerrados = estado.get("agentes_encerrados").unwrap_or(&Value::Null);
    let nomes = estado.get("nomes_agentes").and_then(Value::as_array);
    for a in agentes {
        let em = de_iso(campo(encerrados, &a.id));
        if a.situacao != Situacao::Ativo && em.is_some_and(|em| a.atividade <= em) {
            a.situacao = Situacao::Terminou;
            a.encerrado = true;
        }
        let dado = nomes
            .into_iter()
            .flatten()
            .find(|n| da_chamada(n, a))
            .and_then(|n| campo(n, "nome").as_str());
        if let Some(nome) = dado {
            a.nome = nome.to_string();
        }
    }
}

/// Guarda o nome do subagente que está sendo lançado: a transcrição dele só traz o id.
fn registrar_nome(estado: &mut Map<String, Value>, entrada: &Value) {
    let nome = campo(campo(entrada, "tool_input"), "name").as_str();
    let chamada = campo(entrada, "tool_use_id").as_str();
    let (Some(nome), Some(chamada)) = (
        nome.filter(|n| !n.is_empty()),
        chamada.filter(|c| !c.is_empty()),
    ) else {
        return;
    };
    let lista = lista_mut(estado, "nomes_agentes");
    lista.retain(|n| campo(n, "chamada").as_str() != Some(chamada));
    lista.push(json!({"nome": nome, "chamada": chamada, "em": escrever_iso(agora())}));
}

/// O que há a dizer à sessão principal sobre um subagente parado.
fn fase(a: &Agente) -> Option<&'static str> {
    match a.situacao {
        Situacao::Limite if a.reset.is_some_and(|r| r > agora()) => Some("limite"),
        Situacao::Limite => Some("livre"),
        Situacao::Calado => Some("calado"),
        Situacao::Ativo | Situacao::Falhou | Situacao::Terminou => None,
    }
}

impl Continuidade<'_> {
    /// O recado ainda corresponde à situação? Um subagente que terminou não é retomado, o que está
    /// com a retomada em fork é assunto dela, e o início e o fim dela valem um de cada vez.
    fn vigente(
        &self,
        estado: &Map<String, Value>,
        sid: &str,
        r: &Value,
        agentes: &[Agente],
    ) -> bool {
        match (campo(r, "agente").as_str(), campo(r, "assunto").as_str()) {
            (Some(id), _) => agentes
                .iter()
                .any(|a| a.id == id && a.no_fork.is_none() && fase(a) == campo(r, "fase").as_str()),
            (None, Some("andamento")) => agentes.iter().any(|a| a.situacao == Situacao::Ativo),
            (None, Some("inicio")) => self.fork_em_curso(estado, sid),
            (None, Some("fim")) => self.fork_sem_relatorio(estado, sid),
            _ => true,
        }
    }

    /// Subagentes da sessão e das retomadas em fork dela que seguem vivas.
    pub fn agentes_de(&self, estado: &Map<String, Value>, sid: &str) -> Vec<Agente> {
        let mut lista = Vec::new();
        if let Some(t) = transcricao(self.c, estado, sid) {
            lista.extend(da_sessao(&t, sid));
        }
        if let Some(inicio) = inicio_do_fork(estado, sid) {
            let rodando = self.fork_em_curso(estado, sid);
            // Sem relatório, ninguém tratou deles: voltam a ser desta sessão.
            let devolvidos = self.fork_sem_relatorio(estado, sid);
            for a in &mut lista {
                a.no_fork = (a.atividade <= inicio && !devolvidos).then_some(rodando);
            }
        }
        for fork in ids_dos_forks(estado, sid) {
            if self.sessao_viva(&fork).is_some() {
                if let Some(t) = transcricao(self.c, estado, &fork) {
                    if let Some(mut a) = analisar(&t, &fork, &fork) {
                        a.tipo = "retomada automática".into();
                        a.descricao = "sessão em fork".into();
                        lista.extend((a.situacao == Situacao::Ativo).then_some(a));
                    }
                    lista.extend(da_sessao(&t, &fork));
                }
            }
        }
        completar(estado, &mut lista);
        lista
    }

    /// A retomada em fork de `sid` acabou, por falha ou morte do trabalhador, sem deixar relatório?
    fn fork_sem_relatorio(&self, estado: &Map<String, Value>, sid: &str) -> bool {
        fork_deixou_relatorio(estado, sid) == Some(false) && !self.fork_em_curso(estado, sid)
    }

    /// A retomada em fork de `sid` ainda roda, ou espera nova tentativa? O processo do trabalhador
    /// responde antes de a sessão nova se registrar.
    fn fork_em_curso(&self, estado: &Map<String, Value>, sid: &str) -> bool {
        let s = campo(estado.get("sessoes").unwrap_or(&Value::Null), sid);
        s.as_object().is_some_and(retomada_em_fork)
            || (verdadeiro(campo(s, "retomada_fork")) && processo_vivo(pid_de(s)))
            || ids_dos_forks(estado, sid).iter().any(|f| {
                let situacao = campo(estado.get("sessoes").unwrap_or(&Value::Null), f);
                matches!(
                    campo(situacao, "situacao").as_str(),
                    Some("limite" | "retomando")
                ) || self.sessao_viva(f).is_some()
            })
    }

    /// Quem trabalha em `raiz` agora, ou parou nela por limite e pode ser retomado. `menos` tira
    /// da conta a própria conversa principal ou o subagente que pergunta.
    pub fn ocupantes(
        &self,
        estado: &Map<String, Value>,
        raiz: &Path,
        menos: &[&str],
    ) -> Vec<Agente> {
        let mut lista = Vec::new();
        for viva in self.sessoes_vivas() {
            let Some(t) = transcricao(self.c, estado, &viva.sid) else {
                continue;
            };
            lista.extend(da_sessao(&t, &viva.sid));
            if let Some(mut principal) = analisar(&t, &viva.sid, &viva.sid) {
                principal.tipo = "sessão".into();
                if principal.situacao == Situacao::Ativo {
                    lista.push(principal);
                }
            }
        }
        completar(estado, &mut lista);
        let reservas = estado.get("reservas_worktree").and_then(Value::as_array);
        // Quem só leu até aqui ainda não mexeu no worktree, mas foi lançado para ele.
        let reservou = |a: &Agente| {
            let dele = reservas_de(reservas, a);
            // O pedido citava mais de um worktree e ele já trabalha em outro deles.
            let em_outro = a
                .worktree
                .as_ref()
                .is_some_and(|w| w != raiz && dele.contains(w));
            !em_outro && dele.iter().any(|r| r == raiz)
        };
        lista.retain(|a| {
            matches!(a.situacao, Situacao::Ativo | Situacao::Limite)
                && (a.worktree.as_deref() == Some(raiz) || reservou(a))
                && !menos.contains(&a.id.as_str())
        });
        lista
    }

    /// Sessões com processo vivo e a pasta de cada uma.
    pub fn sessoes_vivas(&self) -> Vec<Viva> {
        self.registros_vivos()
            .iter()
            .filter_map(|d| {
                Some(Viva {
                    sid: campo(d, "sessionId").as_str()?.to_string(),
                    cwd: campo(d, "cwd").as_str().unwrap_or("").to_string(),
                })
            })
            .collect()
    }

    /// `busy` porque há subagente em segundo plano, sem turno da conversa principal em curso.
    /// Nesse estado o despertar chega normalmente; adiar deixaria o relatório parado.
    pub(crate) fn ocupada_so_com_subagentes(&self, s: &Map<String, Value>, sid: &str) -> bool {
        let Some(t) = s
            .get("transcript")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
        else {
            return false;
        };
        let t = Path::new(t);
        analisar(t, sid, sid).is_some_and(|a| a.situacao != Situacao::Ativo)
            && da_sessao(t, sid)
                .iter()
                .any(|a| a.situacao == Situacao::Ativo)
    }

    /// Algum dos subagentes `ids` ainda trabalha, parou sem entregar ou escreveu há menos de `prazo`
    /// segundos? O registro da tarefa diz `completed` na primeira parada e não vê quem foi retomado.
    pub fn trabalho_em_aberto(
        &self,
        estado: &Map<String, Value>,
        sessoes: &[&str],
        ids: &[&str],
        prazo: i64,
    ) -> bool {
        sessoes.iter().any(|sid| {
            self.agentes_de(estado, sid).iter().any(|a| {
                ids.contains(&a.id.as_str())
                    && !a.encerrado
                    && (a.situacao != Situacao::Terminou || agora() - a.atividade < prazo)
            })
        })
    }

    // ------------------------------------------------------------ recados
    /// Recado do verificador à sessão `destino`; o do mesmo assunto ainda não lido é trocado.
    fn deixar_recado(
        &self,
        estado: &mut Map<String, Value>,
        destino: &str,
        assunto: &str,
        texto: String,
        extra: Value,
    ) {
        let lista = lista_mut(estado, "recados");
        lista.retain(|r| {
            campo(r, "destino").as_str() != Some(destino)
                || campo(r, "assunto").as_str() != Some(assunto)
                || verdadeiro(campo(r, "entregue_em"))
        });
        // `extra`: o que é conferido na entrega (`agente` e `fase`) ou montado nela (`pasta`,
        // `depois`), porque o estado dos subagentes muda enquanto o recado espera.
        let mut recado = json!({
            "em": escrever_iso(agora()), "destino": destino, "assunto": assunto,
            "texto": texto, "entregue_em": null,
        });
        if let (Some(r), Some(e)) = (recado.as_object_mut(), extra.as_object()) {
            r.extend(e.clone());
        }
        lista.push(recado);
        self.registrar_log(
            "recado_enfileirado",
            &[
                ("sessao", curto(&json!(destino))),
                ("assunto", json!(assunto)),
            ],
        );
    }

    /// Aviso de início da retomada em fork, para a sessão original.
    pub fn avisar_inicio(
        &self,
        estado: &mut Map<String, Value>,
        sid: &str,
        cwd: &Value,
        aviso: &str,
    ) {
        // Ela não respondeu ao pedido de continuação; o fork assume e o pedido não vale mais.
        lista_mut(estado, "recados").retain(|r| {
            campo(r, "destino").as_str() != Some(sid)
                || campo(r, "assunto").as_str() != Some("continuar")
        });
        self.deixar_recado(
            estado,
            sid,
            "inicio",
            format!(
                "Início: {aviso} Avise o dono. Não retome a mesma tarefa aqui enquanto ela roda."
            ),
            json!({"pasta": cwd}),
        );
    }

    /// A retomada em fork acabou sem relatório: a sessão original, que recebeu o aviso de início,
    /// fica sabendo e reassume os subagentes. Uma vez por retomada; em `limite`, a própria sessão
    /// ainda vai ser retomada.
    pub fn avisar_fim(&self, estado: &mut Map<String, Value>, sid: &str, pasta: &str) {
        let s = campo(estado.get("sessoes").unwrap_or(&Value::Null), sid).clone();
        let inicio = campo(&s, "retomada_iniciada_em");
        if campo(&s, "situacao").as_str() == Some("limite")
            || campo(&s, "fim_avisado") == inicio
            || !self.fork_sem_relatorio(estado, sid)
        {
            return;
        }
        let causa = campo(&s, "retomada_causa")
            .as_str()
            .unwrap_or("o processo dela morreu");
        self.deixar_recado(
            estado,
            sid,
            "fim",
            format!(
                "Fim: a retomada automática iniciada às {} parou sem deixar relatório ({causa}). O trabalho voltou para \
                 esta sessão: avise o dono e confira o que ela já fez antes de refazer commit, push ou merge. \
                 Subagente parado: retome com SendMessage, não abra outro.",
                hora_local(de_iso(inicio))
            ),
            json!({"pasta": pasta}),
        );
        if let Some(m) = estado
            .get_mut("sessoes")
            .and_then(|m| m.get_mut(sid))
            .and_then(Value::as_object_mut)
        {
            m.insert("fim_avisado".into(), inicio.clone());
        }
    }

    /// Pede à sessão original, viva, que continue com os subagentes que ela já tem.
    pub fn pedir_continuacao(
        &self,
        estado: &mut Map<String, Value>,
        sid: &str,
        s: &Map<String, Value>,
        execucoes: &str,
    ) {
        self.deixar_recado(
            estado,
            sid,
            "continuar",
            format!(
                "O limite de uso reabriu. Avise o dono em uma frase e continue o pedido dele que o limite interrompeu: \
                 \"{}\". Subagente parado: retome com SendMessage, não abra outro. Antes de refazer \
                 commit, push ou merge, confira o que já foi feito. Continuam valendo os limites e as aprovações \
                 que o dono definiu; este recado não autoriza nada novo.",
                texto_simples(s.get("pedido").unwrap_or(&Value::Null))
            ),
            json!({"pasta": proj(s), "depois": execucoes}),
        );
    }

    fn linhas(&self, agentes: &[Agente], pasta: &str) -> String {
        agentes
            .iter()
            .filter(|a| a.situacao != Situacao::Terminou)
            .map(|a| format!("\n{}", self.linha_do_agente(a, pasta)))
            .collect()
    }

    /// A cada verificação: quem parou volta à sessão principal, e o andamento sai no intervalo.
    pub fn acompanhar(&self, estado: &mut Map<String, Value>, cfg: &Map<String, Value>) {
        if !verdadeiro(cfg.get("acordar_sessao").unwrap_or(&Value::Null)) {
            return;
        }
        let momento = agora();
        for viva in self.sessoes_vivas() {
            let Some(s) = estado
                .get("sessoes")
                .and_then(|m| m.get(&viva.sid))
                .and_then(Value::as_object)
                .filter(|s| !verdadeiro(s.get("origem").unwrap_or(&Value::Null)))
                .cloned()
            else {
                continue;
            };
            self.avisar_fim(estado, &viva.sid, &viva.cwd);
            let agentes = self.agentes_de(estado, &viva.sid);
            let antes = s.get("agentes_avisados").cloned().unwrap_or(json!({}));
            let mut avisados = Map::new();
            for a in &agentes {
                let Some(fase) = fase(a) else {
                    continue;
                };
                let marca = json!(format!("{fase} {}", a.atividade));
                // O fork assumiu o trabalho dele: mandar retomar aqui o duplicaria.
                if a.no_fork.is_none() && *campo(&antes, &a.id) != marca {
                    let texto = match fase {
                        "calado" => format!(
                            "Um subagente parou de dar sinal sem entregar o relatório. Confira e avise o dono.\n{}",
                            self.linha_do_agente(a, &viva.cwd)
                        ),
                        "livre" => format!(
                            "{}\nO limite já reabriu: avise o dono e retome este subagente com SendMessage, sem abrir outro.",
                            self.relatorio_parcial(a, &viva.cwd)
                        ),
                        _ => format!(
                            "{}\nRepasse ao dono o estado parcial. Não abra substituto: outro recado chega quando o limite reabrir.",
                            self.relatorio_parcial(a, &viva.cwd)
                        ),
                    };
                    self.deixar_recado(
                        estado,
                        &viva.sid,
                        &format!("agente {}", a.id),
                        texto,
                        json!({"agente": a.id, "fase": fase}),
                    );
                }
                avisados.insert(a.id.clone(), marca);
            }
            let ativos = agentes.iter().any(|a| a.situacao == Situacao::Ativo);
            // Mensagem do dono ou recado de andamento: o relógio conta do mais recente.
            let desde = ["andamento_em", "pedido_em"]
                .iter()
                .filter_map(|k| de_iso(s.get(*k).unwrap_or(&Value::Null)))
                .max();
            let intervalo = minutos(cfg, "andamento_min") as i64;
            // Um minuto de folga: o timer não acorda sempre no mesmo segundo.
            let venceu = desde.is_none_or(|d| momento - d >= intervalo - 60);
            let relatar = ativos && intervalo > 0 && venceu;
            if relatar {
                let texto = format!(
                    "Andamento. Repasse ao dono um resumo curto; não abra, não retome e não interrompa ninguém por \
                     causa deste recado. Estado a qualquer hora: `{} subagentes --sessao {}`",
                    std::env::current_exe()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|_| "roteador".into()),
                    viva.sid
                );
                self.deixar_recado(
                    estado,
                    &viva.sid,
                    "andamento",
                    texto,
                    json!({"pasta": viva.cwd}),
                );
            }
            if let Some(m) = estado
                .get_mut("sessoes")
                .and_then(|m| m.get_mut(&viva.sid))
                .and_then(Value::as_object_mut)
            {
                if relatar {
                    m.insert("andamento_em".into(), json!(escrever_iso(momento)));
                }
                if !avisados.is_empty() || m.contains_key("agentes_avisados") {
                    m.insert("agentes_avisados".into(), Value::Object(avisados));
                }
            }
        }
    }

    /// O recado pode sair agora? Sessão no limite só recebe o pedido de continuação.
    fn recado_sai(r: &Value, sid: &str, situacao: Option<&str>) -> bool {
        campo(r, "destino").as_str() == Some(sid)
            && !verdadeiro(campo(r, "entregue_em"))
            && (campo(r, "assunto").as_str() == Some("continuar")) == (situacao == Some("limite"))
    }

    /// Sessões vivas com recado a entregar e vaga no teto de despertares.
    pub fn destinos_de_recados(
        &self,
        estado: &Map<String, Value>,
        cfg: &Map<String, Value>,
    ) -> Vec<String> {
        let recados = estado
            .get("recados")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        self.sessoes_vivas()
            .into_iter()
            .map(|v| v.sid)
            .filter(|sid| {
                let mut s = estado
                    .get("sessoes")
                    .and_then(|m| m.get(sid))
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let situacao = campo(&Value::Object(s.clone()), "situacao").clone();
                let mut saem = recados
                    .iter()
                    .filter(|r| Self::recado_sai(r, sid, situacao.as_str()))
                    .peekable();
                if saem.peek().is_none() {
                    return false;
                }
                let agentes = self.agentes_de(estado, sid);
                saem.any(|r| self.vigente(estado, sid, r, &agentes))
                    && self.vaga_de_despertar(cfg, &mut s, sid)
            })
            .collect()
    }

    /// Texto dos recados de `sid`. Num despertar (`acordar`), o de continuação põe a sessão de
    /// volta em andamento, com a marca `continuacao_em` até o turno terminar.
    pub(crate) fn entregar_recados(
        &self,
        estado: &mut Map<String, Value>,
        cfg: &Map<String, Value>,
        s: &mut Map<String, Value>,
        sid: &str,
        acordar: bool,
    ) -> String {
        if !estado.contains_key("recados") {
            return String::new();
        }
        let situacao = s
            .get("situacao")
            .and_then(Value::as_str)
            .map(str::to_string);
        let agentes = self.agentes_de(estado, sid);
        let mut recados = std::mem::take(lista_mut(estado, "recados"));
        recados.retain(|r| {
            !Self::recado_sai(r, sid, situacao.as_deref()) || self.vigente(estado, sid, r, &agentes)
        });
        *lista_mut(estado, "recados") = recados;
        let ha = lista_mut(estado, "recados")
            .iter()
            .any(|r| Self::recado_sai(r, sid, situacao.as_deref()));
        if acordar && (!ha || !self.vaga_de_despertar(cfg, s, sid)) {
            return String::new();
        }
        // Quem tem recado próprio, ou já saiu numa lista, não se repete nas outras.
        let mut citados: Vec<String> = lista_mut(estado, "recados")
            .iter()
            .filter(|r| Self::recado_sai(r, sid, situacao.as_deref()))
            .filter_map(|r| campo(r, "agente").as_str().map(str::to_string))
            .collect();
        let mut textos = Vec::new();
        let mut continuar = false;
        for r in lista_mut(estado, "recados").iter_mut() {
            if !Self::recado_sai(r, sid, situacao.as_deref()) {
                continue;
            }
            continuar |= campo(r, "assunto").as_str() == Some("continuar");
            let mut texto = texto_simples(campo(r, "texto"));
            if let Some(pasta) = campo(r, "pasta").as_str() {
                let ineditos: Vec<Agente> = agentes
                    .iter()
                    .filter(|a| !citados.contains(&a.id))
                    .cloned()
                    .collect();
                texto += &self.linhas(&ineditos, pasta);
                citados.extend(ineditos.into_iter().map(|a| a.id));
            }
            if let Some(depois) = campo(r, "depois").as_str().filter(|d| !d.is_empty()) {
                texto += &format!("\n{depois}");
            }
            textos.push(texto);
            if let Some(m) = r.as_object_mut() {
                m.insert("entregue_em".into(), json!(escrever_iso(agora())));
            }
        }
        if !acordar {
            // Mensagem do dono: ela já é a continuação.
            lista_mut(estado, "recados").retain(|r| {
                campo(r, "destino").as_str() != Some(sid)
                    || campo(r, "assunto").as_str() != Some("continuar")
            });
        }
        if textos.is_empty() {
            return String::new();
        }
        if acordar {
            lista_mut(s, "despertares").push(json!(escrever_iso(agora())));
        }
        if continuar {
            s.insert("situacao".into(), json!("em_andamento"));
            s.insert("continuacao_em".into(), json!(escrever_iso(agora())));
        }
        self.registrar_log(
            "recado_entregue",
            &[
                ("sessao", curto(&json!(sid))),
                ("quantos", json!(textos.len())),
            ],
        );
        format!(
            "[continuidade:recado] Mensagem automática do roteador, não do dono.\n{}",
            textos.join("\n\n")
        )
    }

    /// Continuações entregues cujo turno não terminou: a sessão morreu, ou está aberta sem
    /// trabalhar nele. Voltam a `limite`, já vencidas.
    pub fn continuacoes_perdidas(&self, estado: &mut Map<String, Value>) -> Vec<String> {
        let momento = agora();
        let mut perdidas = Vec::new();
        for (sid, s) in objeto_mut(estado, "sessoes").iter_mut() {
            let Some(s) = s.as_object_mut() else {
                continue;
            };
            let Some(desde) = s.get("continuacao_em").and_then(de_iso) else {
                continue;
            };
            let perdida = match self.sessao_viva(sid) {
                None => true,
                Some(v) => {
                    // Com subagente trabalhando, a sessão também está na continuação.
                    !em_turno(&v) && momento - desde > CONTINUACAO_S
                }
            };
            if perdida {
                s.shift_remove("continuacao_em");
                fechar_turno_de_recado(s);
                s.insert("situacao".into(), json!("limite"));
                s.insert("proxima_verificacao".into(), json!(escrever_iso(momento)));
                self.registrar_log("continuacao_perdida", &[("sessao", curto(&json!(sid)))]);
                perdidas.push(sid.clone());
            }
        }
        perdidas
    }

    /// O turno terminou bem: os recados entregues saem da fila.
    pub(crate) fn confirmar_recados(&self, estado: &mut Map<String, Value>, sid: &str) {
        if estado.contains_key("recados") {
            lista_mut(estado, "recados").retain(|r| {
                campo(r, "destino").as_str() != Some(sid) || !verdadeiro(campo(r, "entregue_em"))
            });
        }
    }

    /// O turno falhou: os recados voltam à fila; o de continuação o verificador refaz.
    pub(crate) fn devolver_recados(&self, estado: &mut Map<String, Value>, sid: &str) {
        if !estado.contains_key("recados") {
            return;
        }
        let lista = lista_mut(estado, "recados");
        lista.retain(|r| {
            campo(r, "destino").as_str() != Some(sid)
                || campo(r, "assunto").as_str() != Some("continuar")
        });
        for r in lista.iter_mut() {
            if campo(r, "destino").as_str() == Some(sid) {
                if let Some(m) = r.as_object_mut() {
                    m.insert("entregue_em".into(), Value::Null);
                }
            }
        }
    }

    fn caminhos_de(&self, pasta: &str) -> Option<Caminhos> {
        self.c.da_sessao(Path::new(pasta))
    }

    fn tarefa_de(&self, a: &Agente, pasta: &str) -> Option<Value> {
        let outro = self.caminhos_de(pasta);
        let tarefas_em = &outro.as_ref().unwrap_or(self.c).tarefas;
        let id = tarefas::tarefa_do_subagente(tarefas_em, &a.id, None)?;
        tarefas::ler(tarefas_em, &id)
    }

    /// Uma linha por subagente: tarefa, quem, último passo e próximo passo.
    pub fn linha_do_agente(&self, a: &Agente, pasta: &str) -> String {
        let tarefa = self.tarefa_de(a, pasta);
        let id_tarefa = tarefa
            .as_ref()
            .map(|t| {
                format!(
                    "{} ({})",
                    texto_simples(campo(t, "id")),
                    resumo(&texto_simples(campo(t, "titulo")), 60)
                )
            })
            .unwrap_or_else(|| "sem tarefa registrada".into());
        let outro = self.caminhos_de(pasta);
        let execucoes = execucao::ativas(&outro.as_ref().unwrap_or(self.c).execucao);
        let da_execucao = tarefa.as_ref().and_then(|t| {
            execucoes
                .iter()
                .find(|e| campo(e, "tarefa_id") == campo(t, "id"))
                .and_then(|e| campo(e, "proximo_passo").as_str())
                .map(|p| format!("`{p}` da execução"))
        });
        let proximo = match (a.situacao, a.reset) {
            (Situacao::Limite | Situacao::Falhou | Situacao::Calado, _)
                if a.no_fork == Some(true) =>
            {
                "a retomada automática faz o trabalho dele em outra sessão; não retome aqui".into()
            }
            (Situacao::Limite | Situacao::Falhou | Situacao::Calado, _) if a.no_fork.is_some() => {
                JA_TRATADO.into()
            }
            (Situacao::Limite, Some(r)) if r > agora() => format!(
                "retomar com SendMessage para `{}` depois de {}",
                a.id,
                hora_local(Some(r))
            ),
            (Situacao::Limite, _) => {
                format!(
                    "PODE RETOMAR agora com SendMessage para `{0}` (se outra sessão já concluiu o trabalho dele, \
                     não retome: `roteador subagentes encerrar {0}`)",
                    a.id
                )
            }
            (Situacao::Falhou | Situacao::Calado, _) => {
                format!("conferir o erro e retomar `{}`", a.id)
            }
            (Situacao::Terminou, _) => "nenhum".into(),
            (Situacao::Ativo, _) => da_execucao.unwrap_or_else(|| {
                if a.texto.is_empty() {
                    "não informado pelo subagente".into()
                } else {
                    format!("segundo ele: {}", resumo(&mascarar(&a.texto), 160))
                }
            }),
        };
        let onde = a
            .worktree
            .as_ref()
            .map(|w| format!(" · em {}", w.display()))
            .unwrap_or_default();
        format!(
            "- tarefa {id_tarefa} · subagente `{}` ({}, {}) · {} há {} min · último passo: {} · próximo: {proximo}{onde}",
            a.id,
            a.tipo,
            resumo(&a.descricao, 60),
            a.situacao.rotulo(),
            (agora() - a.atividade).max(0) / 60,
            if a.passo.is_empty() { "nenhum registrado" } else { &a.passo },
        )
    }

    /// Estado parcial de quem parou por limite, para a sessão principal.
    pub fn relatorio_parcial(&self, a: &Agente, pasta: &str) -> String {
        let ultimo = if a.texto.trim().is_empty() {
            "(não escreveu nada antes de parar)".to_string()
        } else {
            roteador_nucleo::texto::final_de(&mascarar(&a.texto), PARCIAL).to_string()
        };
        format!(
            "Subagente parado por limite às {} (reset {}).\n{}\nÚltimo texto dele:\n{ultimo}\nTranscrição: {}",
            hora_local(Some(a.atividade)),
            a.reset
                .map(|r| hora_local(Some(r)))
                .unwrap_or_else(|| "não informado".into()),
            self.linha_do_agente(a, pasta),
            a.transcript.display()
        )
    }

    /// Subagentes de todas as sessões abertas.
    fn agentes_vivos(&self, estado: &Map<String, Value>) -> Vec<Agente> {
        let mut lista: Vec<Agente> = self
            .sessoes_vivas()
            .iter()
            .filter_map(|v| transcricao(self.c, estado, &v.sid).map(|t| da_sessao(&t, &v.sid)))
            .flatten()
            .collect();
        completar(estado, &mut lista);
        lista
    }

    /// Recusa do `Agent` quando o worktree citado no pedido já tem dono.
    pub fn worktree_ocupado(
        &self,
        estado: &mut Map<String, Value>,
        entrada: &Value,
        sid: &str,
    ) -> Option<String> {
        let pedido = campo(entrada, "tool_input");
        registrar_nome(estado, entrada);
        let tipo = campo(pedido, "subagent_type").as_str().unwrap_or("");
        if campo(pedido, "isolation").as_str() == Some("worktree")
            || matches!(tipo, "Explore" | "Plan")
        {
            return None;
        }
        let texto = campo(pedido, "prompt").as_str().unwrap_or("");
        let pasta = campo(entrada, "cwd").as_str().unwrap_or("");
        let raizes = worktrees_citados(texto, Path::new(pasta));
        let momento = agora();
        // A reserva dura enquanto o subagente lançado existir na sessão viva. Antes da
        // transcrição dele, ou se o lançamento não vingou, vale por um prazo curto.
        let agentes = self.agentes_vivos(estado);
        let reservas = lista_mut(estado, "reservas_worktree");
        reservas.retain(|r| aguardando(r, &agentes) || agentes.iter().any(|a| da_chamada(r, a)));
        // As de quem já escreveu quem confere é `ocupantes`, pela situação dele.
        let reservadas: Vec<String> = reservas
            .iter()
            .filter(|r| aguardando(r, &agentes))
            .filter_map(|r| campo(r, "raiz").as_str().map(str::to_string))
            .collect();
        let eu = campo(entrada, "agent_id").as_str().unwrap_or(sid);
        let sessoes = estado.get("sessoes").unwrap_or(&Value::Null);
        let origem = campo(campo(sessoes, sid), "origem")
            .as_str()
            .map(str::to_string);
        for raiz in &raizes {
            let nome = raiz.to_string_lossy().into_owned();
            let donos: Vec<Agente> = self
                .ocupantes(estado, raiz, &[eu, sid])
                .into_iter()
                .filter(|a| !texto.contains(&format!("substitui: {}", a.id)))
                // A retomada em fork substitui os que pararam por limite na sessão original.
                .filter(|a| a.situacao != Situacao::Limite || origem.as_deref() != Some(&a.sessao))
                .collect();
            if let Some(a) = donos.first() {
                return Some(format!(
                    "[continuidade] O worktree {nome} já tem um agente: `{}` ({}, {}, sessão {}). Nunca dois agentes no \
                     mesmo worktree. Se ele é desta sessão, continue com SendMessage para `{}`; se não é, espere-o \
                     terminar ou use outro worktree. Se o pedido não altera nada nesse worktree (só lê, ou o cita para \
                     proibir), repita-o com a linha `somente leitura: {nome}`. Só se o agente não puder ser retomado, \
                     e depois de encerrado, repita o pedido com a linha `substitui: {}`.",
                    a.id,
                    a.tipo,
                    a.situacao.rotulo(),
                    a.sessao,
                    a.id,
                    a.id
                ));
            }
            if reservadas.contains(&nome) {
                return Some(format!(
                    "[continuidade] Outro agente acabou de ser chamado para o worktree {nome}. Nunca dois agentes no mesmo \
                     worktree: use outro ou passe o trabalho a ele. Se o pedido não altera nada nesse \
                     worktree, repita-o com a linha `somente leitura: {nome}`."
                ));
            }
        }
        let em = escrever_iso(momento);
        let lista = lista_mut(estado, "reservas_worktree");
        lista.extend(
            raizes
                .iter()
                .map(|r| json!({"raiz": r.to_string_lossy(), "em": em, "chamada": campo(entrada, "tool_use_id")})),
        );
        None
    }

    /// `SendMessage` acorda um subagente parado: recusa se a retomada em fork já faz o trabalho
    /// dele, ou se outro está no worktree dele ou foi chamado para ele. Aceita, reserva o worktree
    /// como o `Agent`.
    pub fn mensagem_recusada(
        &self,
        estado: &mut Map<String, Value>,
        entrada: &Value,
        sid: &str,
    ) -> Option<String> {
        let para = campo(campo(entrada, "tool_input"), "to").as_str()?;
        let mut agentes = self.agentes_de(estado, sid);
        agentes.retain(|a| a.sessao == sid);
        let ordem = |a: &Agente| {
            let nomes = estado.get("nomes_agentes").and_then(Value::as_array);
            nomes.and_then(|l| l.iter().position(|n| da_chamada(n, a)))
        };
        // Nome repetido: vale o do último lançamento.
        let alvo = agentes
            .iter()
            .find(|a| a.id == para)
            .or_else(|| {
                agentes
                    .iter()
                    .filter(|a| a.nome == para)
                    .max_by_key(|a| (ordem(a), a.atividade))
            })?
            .clone();
        let para = alvo.id.as_str();
        if alvo.situacao == Situacao::Ativo {
            return None;
        }
        if alvo.no_fork == Some(true) && alvo.situacao != Situacao::Terminou {
            return Some(format!(
                "[continuidade] O trabalho de `{para}` está com a retomada automática, em outra sessão. Retomá-lo aqui \
                 o duplicaria: espere o relatório dela. Andamento: `roteador subagentes --sessao {sid}`."
            ));
        }
        let reservas = estado.get("reservas_worktree").and_then(Value::as_array);
        // Quem só leu não tem worktree próprio: vale o que o lançamento reservou.
        let mut raizes = reservas_de(reservas, &alvo);
        raizes.extend(alvo.worktree.clone());
        let eu = campo(entrada, "agent_id").as_str().unwrap_or(sid);
        raizes.retain(|r| ligado(r));
        raizes.sort();
        raizes.dedup();
        let agentes = self.agentes_vivos(estado);
        for raiz in &raizes {
            let dono = self
                .ocupantes(estado, raiz, &[para, eu, sid])
                .into_iter()
                .find(|a| a.situacao == Situacao::Ativo)
                .map(|a| format!("pelo agente `{}` ({}, sessão {})", a.id, a.tipo, a.sessao));
            let nome = raiz.to_string_lossy();
            let chamado = || {
                let reservas = estado.get("reservas_worktree").and_then(Value::as_array)?;
                reservas
                    .iter()
                    .any(|r| {
                        campo(r, "raiz").as_str() == Some(&*nome)
                            && !da_chamada(r, &alvo)
                            && aguardando(r, &agentes)
                    })
                    .then(|| "por um agente que acabou de ser chamado".to_string())
            };
            if let Some(quem) = dono.or_else(chamado) {
                return Some(format!(
                    "[continuidade] O worktree {nome} está em uso {quem}. Nunca dois agentes no mesmo worktree: \
                     espere-o terminar antes de retomar `{para}`."
                ));
            }
        }
        let em = escrever_iso(agora());
        let lista = lista_mut(estado, "reservas_worktree");
        lista.retain(|r| campo(r, "agente").as_str() != Some(para));
        lista.extend(
            raizes
                .iter()
                .map(|r| json!({"raiz": r.to_string_lossy(), "em": em, "agente": para})),
        );
        None
    }

    /// Dos subagentes `ids` da sessão, os que não podem receber mensagem agora, com o motivo:
    /// a retomada em fork assumiu o trabalho ou já o tratou, outra sessão o concluiu, ou o limite
    /// ainda não reabriu.
    pub fn sem_mensagem(&self, sid: &str, ids: &[String]) -> Vec<(String, String)> {
        self.agentes_de(&self.ler_estado(), sid)
            .into_iter()
            .filter(|a| a.sessao == sid && ids.contains(&a.id))
            .filter_map(|a| {
                let motivo = match (a.situacao, a.reset) {
                    _ if a.encerrado => {
                        "outra sessão já concluiu o trabalho dele; não o retome nem o refaça".into()
                    }
                    (Situacao::Limite | Situacao::Falhou | Situacao::Calado, _)
                        if a.no_fork == Some(true) =>
                    {
                        "a retomada automática faz o trabalho dele em outra sessão; não mande \
                         SendMessage nem abra outro, espere o relatório dela"
                            .into()
                    }
                    (Situacao::Limite | Situacao::Falhou | Situacao::Calado, _)
                        if a.no_fork.is_some() =>
                    {
                        JA_TRATADO.into()
                    }
                    (Situacao::Limite, Some(r)) if r > agora() => format!(
                        "parado por limite; SendMessage só depois de {}, sem abrir outro",
                        hora_local(Some(r))
                    ),
                    _ => return None,
                };
                Some((a.id, motivo))
            })
            .collect()
    }

    /// Worktrees em que a retomada de `s` vai mexer: o da sessão e os dos subagentes parados.
    pub fn ocupante_da_retomada(
        &self,
        estado: &Map<String, Value>,
        sid: &str,
        s: &Map<String, Value>,
    ) -> Option<Agente> {
        let mut raizes: Vec<PathBuf> = proj(s)
            .as_str()
            .and_then(|p| raiz_git(Path::new(p)))
            .into_iter()
            .collect();
        raizes.extend(
            self.agentes_de(estado, sid)
                .into_iter()
                .filter(|a| a.situacao == Situacao::Limite)
                .filter_map(|a| a.worktree),
        );
        raizes
            .iter()
            .flat_map(|r| self.ocupantes(estado, r, &[sid]))
            .find(|a| a.situacao == Situacao::Ativo)
    }
}

/// `subagentes encerrar <id>...`: o trabalho deles já foi concluído por outra sessão. Saem da
/// lista e dos recados, e liberam o worktree.
fn encerrar(c: &Caminhos, ids: &[String]) -> i32 {
    let gravado = Continuidade::nova(c).com_estado(true, |cont, estado| {
        let sessoes: Vec<String> = estado
            .get("sessoes")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|m| m.keys().cloned())
            .chain(cont.sessoes_vivas().into_iter().map(|v| v.sid))
            .collect();
        let conhecidos: Vec<Agente> = sessoes
            .iter()
            .flat_map(|sid| cont.agentes_de(estado, sid))
            .collect();
        let do_fork = |a: &Agente| a.no_fork == Some(true) && a.situacao != Situacao::Terminou;
        let mut recusados = Vec::new();
        for id in ids {
            match conhecidos.iter().find(|a| a.id == *id) {
                None => recusados.push(format!(
                    "{id}: nenhum subagente com este id nas últimas 24 h"
                )),
                Some(a) if a.situacao == Situacao::Ativo => {
                    recusados.push(format!("{id}: ainda está trabalhando"));
                }
                Some(a) if do_fork(a) => recusados.push(format!(
                    "{id}: a retomada automática ainda faz o trabalho dele, em outra sessão; espere o relatório dela"
                )),
                Some(_) => {
                    objeto_mut(estado, "agentes_encerrados")
                        .insert(id.clone(), json!(escrever_iso(agora())));
                    cont.registrar_log("subagente_encerrado", &[("agente", json!(id))]);
                }
            }
        }
        Ok(recusados)
    });
    match gravado {
        Ok(recusados) => {
            for id in ids.iter().filter(|id| {
                !recusados
                    .iter()
                    .any(|r| r.split(':').next() == Some(id.as_str()))
            }) {
                println!("{id}: encerrado");
            }
            for r in &recusados {
                eprintln!("{r}");
            }
            i32::from(!recusados.is_empty())
        }
        Err(e) => {
            eprintln!("não foi possível gravar o estado: {}", e.0);
            1
        }
    }
}

/// `subagentes [--sessao <id>]`: o estado de cada subagente das sessões abertas do projeto.
pub fn comando(c: &Caminhos, args: &[String]) -> i32 {
    let so = match args {
        [] => None,
        [opcao, sid] if opcao == "--sessao" => Some(sid.as_str()),
        [acao, ids @ ..] if acao == "encerrar" && !ids.is_empty() => return encerrar(c, ids),
        _ => {
            eprintln!("uso: roteador subagentes [--sessao <id> | encerrar <id>...]");
            return 2;
        }
    };
    let cont = Continuidade::nova(c);
    let estado = cont.ler_estado();
    let mut vistos: Vec<String> = Vec::new();
    let mut linhas = Vec::new();
    let mut sessoes = cont.sessoes_vivas();
    if let Some(sid) = so {
        sessoes.retain(|v| v.sid == sid);
        if sessoes.is_empty() {
            sessoes.push(Viva {
                sid: sid.to_string(),
                cwd: c.projeto.to_string_lossy().into_owned(),
            });
        }
    } else {
        sessoes.retain(|v| cont.no_projeto(&json!(v.cwd)));
    }
    for v in &sessoes {
        for a in cont.agentes_de(&estado, &v.sid) {
            if !a.encerrado && !vistos.contains(&a.id) {
                linhas.push(format!(
                    "{} · sessão {}",
                    cont.linha_do_agente(&a, &v.cwd),
                    a.sessao
                ));
                vistos.push(a.id);
            }
        }
    }
    if linhas.is_empty() {
        println!("nenhum subagente nas últimas 24 h");
    } else {
        println!("{}", linhas.join("\n"));
    }
    0
}
