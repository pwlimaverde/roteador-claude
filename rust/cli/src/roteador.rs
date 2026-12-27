//! Roteador de modelo + seletor de skill (gancho `UserPromptSubmit`).
//!
//! Monta os textos injetados e grava a linha em
//! `<estado>/decisoes.jsonl` (girada sob trava), mesmo `status.txt`, mesmo estado por
//! sessão em `<estado>/sessoes/<sid>.json` (trava `sessoes.lock`, 2 s) e as mesmas
//! tarefas. A política e a escolha de tarefa vêm do núcleo.

use crate::armazem::{
    acrescentar_jsonl, gravar_json, gravar_json_recuo, ler_json, nome_do_erro, travar,
};
use crate::caminhos::{maquina, rotulo_maquina, Caminhos};
use crate::catalogo::CatalogoArquivos;
use crate::classificador::{self, Erro as ErroCls};
use crate::relogio::agora;
use crate::{catalogo, economia, execucao, selecao, status, tarefas};
use regex::Regex;
use roteador_nucleo::config::{self as nucleo_config, extensao_ativa, fontes_catalogo};
use roteador_nucleo::interno::{MARCA_CONTINUIDADE, PREFIXOS_RETORNO_INTERNO};
use roteador_nucleo::json::{campo, numero, objeto, objeto_mut, texto_simples, verdadeiro};
use roteador_nucleo::mascarar::mascarar;
use roteador_nucleo::politica::{self, ORDEM};
use roteador_nucleo::tarefas::{self as nucleo_tarefas, valido, Motivo};
use roteador_nucleo::tempo::{escrever_iso, ler_iso};
use roteador_nucleo::texto::{espaco, fatiar, primeira_palavra, splitlines, strip};
use serde_json::{json, Map, Value};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

// ------------------------------------------------------------ textos fixos
//
// Os textos não citam caminhos nem regras de um projeto: a pasta das skills vem da
// configuração (`catalogo.pasta`), o comando de execução é o próprio binário em uso e as
// regras do projeto vêm de `regras.md` (guardadas em `regras.texto` ao carregar a config).
// Assim o mesmo binário serve a qualquer projeto sem texto do monorepo de origem.

pub const REGRA_COORDENADOR: &str =
    "[papel da sessão principal] Você responde ao usuário e decide o que delegar.
Faça você mesmo: pergunta, conferência ou mudança pequena que caiba em cerca de 10 chamadas de \
ferramenta, e o que depende do que já foi dito nesta conversa.
Delegue, com o `model` indicado: trabalho com muita saída, partes independentes em paralelo ou \
implementação com pedido fechado.
Se já houver subagente da mesma tarefa, continue com SendMessage. Abra outro só para outro papel ou \
para revisão independente.
Antes de repassar um fato que orienta uma decisão (versão, estado, \"feito\", \"falta\", \"não \
funciona\"), confira você mesmo na fonte. Se não conferir, diga que é relato do subagente. Data de \
arquivo não prova conteúdo. Se um relato contradiz o que você já disse, confira antes de se corrigir.
Não amplie o pedido: o que passar dele é sugestão, não execução.
Este parágrafo é só desta sessão: não o repasse ao subagente.";

pub const LEMBRETE_REGRAS: &str = "[regras] As regras do início da sessão continuam valendo.";

/// Abre a decisão de responder na própria sessão (`economia::vale_direto`).
const DIRETO: &str =
    "[roteador] Pergunta simples: responda você mesmo, nesta sessão, sem abrir subagente, e confira \
na fonte o que afirmar. Se ela passar de cerca de 10 chamadas de ferramenta ou tiver muita saída, \
delegue.";

const AO_FINAL: &str =
    "Se o entregável for texto, ele vem inteiro, à parte do relatório, e você o entrega completo \
ao usuário; se for código, responda com um resumo do que mudou, arquivos e pendências. Se um subagente opus \
não entregar após 2 cobranças, redespache no sonnet e avise. Se ele parar por limite de \
sessão da API, avise e retome com SendMessage depois.";

/// O que pedir ao subagente para o relato dele poder ser conferido.
const EVIDENCIA: &str =
    "Não passe como certo o que não conferiu: marque como \"a conferir\". Peça \
a evidência (comando ou arquivo) de cada fato.";

// Sem a inicial: cada uso completa com "P" (início de frase) ou "p" (meio).
const DELEGUE_LONGO: &str = "asse a \
mensagem do usuário LITERAL (sem os atalhos `#nivel`/`$skill`) e o contexto necessário \
(arquivos citados, decisões recentes e as regras do projeto)";

/// Skills (separadas por vírgula) fora do classificador, no ambiente ou no `.env`.
const FORA_DO_CLASSIFICADOR_ENV: &str = "ROTEADOR_FORA_DO_CLASSIFICADOR";
pub const SKILL_ENTREGA: &str = "entrega-continua";

/// Pastas de skills das fontes ativas, na ordem de precedência (preenchidas ao carregar a
/// configuração): (como aparece no texto, caminho completo).
fn locais_skills(config: &Value) -> Vec<(String, PathBuf)> {
    campo(config, "locais_skills")
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| Some((l.get(0)?.as_str()?.into(), l.get(1)?.as_str()?.into())))
        .collect()
}

/// Pasta (relativa ao projeto) de onde a skill `slug` vem: a primeira fonte que a tem.
pub fn pasta_da_skill(config: &Value, slug: &str) -> String {
    let locais = locais_skills(config);
    locais
        .iter()
        .find(|(_, p)| p.join(slug).join("SKILL.md").is_file())
        .or(locais.first())
        .map(|(rel, _)| rel.clone())
        .unwrap_or_else(|| ".claude/skills".into())
}

/// Onde procurar uma skill qualquer: `` `<pasta>/<slug>/SKILL.md` `` de cada fonte ativa.
pub fn onde_ficam_as_skills(config: &Value) -> String {
    let locais = locais_skills(config);
    let pastas: Vec<String> = locais
        .iter()
        .filter(|(_, p)| p.is_dir())
        .map(|(rel, _)| format!("`{rel}/<slug>/SKILL.md`"))
        .collect();
    if pastas.is_empty() {
        return format!("`{}/<slug>/SKILL.md`", pasta_da_skill(config, ""));
    }
    pastas.join(" ou ")
}

/// Como usar a skill `slug`: (nome para a ferramenta Skill, se o Claude Code a carregou; caminho
/// do `SKILL.md`, se conhecido).
fn uso_da_skill(config: &Value, slug: &str) -> (Option<String>, Option<String>) {
    let local = campo(
        campo(campo(config, "catalogo_da_mensagem"), "locais_skills"),
        slug,
    );
    let caminho = campo(local, "exibir").as_str().map(str::to_string);
    if campo(local, "ferramenta").as_bool() == Some(true) {
        return (Some(slug.to_string()), caminho);
    }
    let da_biblioteca = campo(local, "origem")
        .as_str()
        .is_none_or(|o| o == "biblioteca");
    if da_biblioteca {
        return (
            None,
            Some(format!("{}/{slug}/SKILL.md", pasta_da_skill(config, slug))),
        );
    }
    (None, caminho)
}

/// A skill existe para esta mensagem: está no catálogo ou é um arquivo da biblioteca. Uma herdada
/// de outra mensagem pode ter sumido (plugin desabilitado, sessão que não a carregou).
fn skill_disponivel(config: &Value, slug: &str) -> bool {
    let cat = campo(config, "catalogo_da_mensagem");
    let desligada = campo(cat, "indisponiveis")
        .as_array()
        .is_some_and(|l| l.iter().any(|n| n.as_str() == Some(slug)));
    if desligada {
        return false;
    }
    campo(campo(cat, "locais_skills"), slug).is_object()
        || locais_skills(config)
            .iter()
            .any(|(_, p)| p.join(slug).join("SKILL.md").is_file())
}

fn tirar_skill_indisponivel(config: &Value, d: &mut Map<String, Value>) {
    if verdadeiro(v(d, "skill")) && !skill_disponivel(config, &s(d, "skill")) {
        d.insert("skill".into(), Value::Null);
        d.insert("skill_motivo".into(), json!("indisponivel"));
    }
}

/// "`<caminho>`" (skill em arquivo) ou a chamada da ferramenta Skill, no modo verbal pedido:
/// `ler` completa a frase do arquivo ("Leia e siga") e `chamar`, a da ferramenta ("Invoque").
fn instrucao_da_skill(config: &Value, slug: &str, ler: &str, chamar: &str) -> String {
    match uso_da_skill(config, slug) {
        (Some(nome), caminho) => format!(
            "{chamar} a skill `{nome}` com a ferramenta Skill{}",
            caminho.map_or_else(String::new, |c| format!(" (arquivo: `{c}`)"))
        ),
        (None, caminho) => format!("{ler} `{}`", caminho.unwrap_or_default()),
    }
}

/// Especialista como `subagent_type`. O que o Claude Code não carregou é lido do arquivo por um
/// `general-purpose`.
fn delegado(config: &Value, especialista: &str) -> (String, Option<String>) {
    match catalogo::papel_por_arquivo(campo(config, "catalogo_da_mensagem"), especialista) {
        Some(arquivo) => (
            "general-purpose".into(),
            Some(format!(
                "O papel `{especialista}` não está carregado no Claude Code: instrua o subagente a \
                 ler e assumir `{arquivo}` antes de começar."
            )),
        ),
        None => (especialista.to_string(), None),
    }
}

/// Comando do estado da execução, com o projeto explícito (preenchido ao carregar a configuração).
fn comando_execucao(config: &Value) -> &str {
    campo(config, "comando_execucao")
        .as_str()
        .unwrap_or("roteador execucao")
}

/// Pedido para gravar o ponto da tarefa antes de pausar.
pub fn pedido_do_ponto(config: &Value, tarefa: &str) -> String {
    como_relatar(config)
        .replace("T-…", tarefa)
        .replace("concluida|parcial|bloqueada", "parcial")
}

/// Os quatro tópicos e quem grava: quem executou a tarefa.
fn como_relatar(config: &Value) -> String {
    let comando = campo(config, "comando_relatorio")
        .as_str()
        .unwrap_or("roteador relatorio");
    format!(
        "`## Objetivo`, `## O que foi feito` (em pesquisa, `## O que foi descoberto`), \
`## Resultado` e `## Pendências`, em até 1.500 caracteres, sem narrativa. Se houve mudança ou \
pesquisa, quem executou grava esse texto (no stdin) com `{comando} salvar --tarefa T-… --tipo \
correcao|funcionalidade|pesquisa|operacao --situacao concluida|parcial|bloqueada`"
    )
}

fn ao_final(config: &Value) -> String {
    format!(
        "Ao final: peça ao subagente um relatório só com {}; detalhe longo vai para um arquivo e \
ele devolve o caminho. {AO_FINAL}",
        como_relatar(config)
    )
}

/// Modo `skills`: quem executa é a própria sessão.
fn regra_relatorio(config: &Value) -> String {
    format!(
        "[relatório] Ao terminar uma tarefa com mudança ou pesquisa, resuma-a em {}. Pergunta \
simples não gera relatório.",
        como_relatar(config)
    )
}

/// Pedido do gancho `Stop` quando a tarefa mudou o repositório e ficou sem relatório.
pub fn pedido_de_relatorio(config: &Value, tarefa: &str) -> String {
    format!(
        "[relatório] A tarefa {tarefa} mudou o repositório e ainda não tem relatório. Resuma-a em \
{}. Vale fazer isso nesta sessão. Se a mudança não for desta tarefa, encerre sem relatório: este \
lembrete não se repete.",
        como_relatar(config).replace("T-…", tarefa)
    )
}

/// Regras do projeto (`regras.md`) já carregadas na configuração.
fn texto_das_regras(config: &Value) -> String {
    campo(campo(config, "regras"), "texto")
        .as_str()
        .unwrap_or("")
        .to_string()
}

pub fn regra_delegacao(config: &Value) -> String {
    format!(
        "[delegação] Ao delegar: p{DELEGUE_LONGO} e a linha `tarefa: T-…` da decisão, que o subagente \
usa em `{exec} iniciar --tarefa T-…`. Skills citadas por uma skill ficam em {pasta}. \
Continuação: se já houver subagente da tarefa, continue com SendMessage em vez de abrir outro. \
{EVIDENCIA} {fim}",
        fim = ao_final(config),
        exec = comando_execucao(config),
        pasta = onde_ficam_as_skills(config),
    )
}

pub fn regra_entrega_inicio(config: &Value) -> String {
    format!(
        "[entrega contínua] Quando a mensagem indicar a skill de entrega contínua, quem executa \
(esta sessão ou o subagente) segue o pipeline até onde a skill manda, sem outras paradas manuais e respeitando \
as aprovações humanas que a skill e as regras do projeto exigem, com o estado de cada passo em `{}`.",
        comando_execucao(config)
    )
}

pub fn instrucao_retomada(config: &Value) -> String {
    let exec = comando_execucao(config);
    format!(
        "[retomada] Esta mensagem é a retomada automática depois de um limite de uso, não um \
pedido novo. Continue a tarefa da decisão acima: se havia subagente, retome-o com \
SendMessage; se ele não responder, abra um novo com o mesmo especialista e modelo e passe \
o estado da execução. Antes de qualquer ação com efeito externo (push, merge, rerun, \
branch), rode `{exec} pendentes` e `{exec} verificar <slug>` e continue do próximo passo, \
sem refazer push, merge ou espera de deploy já concluídos."
    )
}

pub fn linha_curta(config: &Value, skill: &str) -> String {
    format!(
        "[entrega contínua] Código: siga também `{}/{skill}/SKILL.md` \
         (se delegar, repasse ao subagente).",
        pasta_da_skill(config, skill)
    )
}

pub fn linha_completa(config: &Value, skill: &str) -> String {
    format!(
        "[entrega contínua] Mudança de código: quem executa (se delegar, repasse esta linha ao \
         subagente) segue também `{}/{skill}/SKILL.md` \
         (pipeline até onde a skill manda, sem outras paradas manuais e respeitando as aprovações humanas \
         exigidas; estado de cada passo em `{}`).",
        pasta_da_skill(config, skill),
        comando_execucao(config)
    )
}

/// Campos da decisão que vão para o estado da sessão.
const CAMPOS_SESSAO: [&str; 17] = [
    "horario",
    "modo",
    "atalho",
    "mensagem",
    "nivel_final",
    "modelo",
    "especialista",
    "skill",
    "skill_chance",
    "entregavel_texto",
    "retomar",
    "falha",
    "comando",
    "jev_ms",
    "nivel_confianca",
    "escalada",
    "tarefa_id",
];

/// Chaves que só existem quando o nível foi perguntado (modo `on`).
const CAMPOS_SO_DO_MODO_ON: [&str; 11] = [
    "nivel_final",
    "modelo",
    "modelo_motivo",
    "escalada",
    "nivel_jev",
    "nivel_confianca",
    "risco",
    "especialista",
    "especialista_motivo",
    "especialista_jev",
    "especialista_confianca",
];

/// Erro que derruba o tratamento da mensagem.
#[derive(Debug)]
pub struct Interno(pub &'static str);

impl From<std::io::Error> for Interno {
    fn from(e: std::io::Error) -> Self {
        Interno(nome_do_erro(&e))
    }
}

// ------------------------------------------------------------ configuração
/// Objeto na chave `chave` de `v` (vazio se faltar).
pub fn objeto_de(v: &Value, chave: &str) -> Map<String, Value> {
    objeto(campo(v, chave))
}

/// Configuração na visão interna; uma v1 em `config.json` é migrada no próprio arquivo.
pub fn carregar_config(c: &Caminhos) -> Result<Value, Interno> {
    let arquivo = c
        .config
        .clone()
        .unwrap_or_else(|| c.home.join("roteador.config.json"));
    let texto = fs::read(&arquivo)?;
    let texto = String::from_utf8(texto).map_err(|_| Interno("texto_invalido"))?;
    let mut dados: Value = serde_json::from_str(&texto).map_err(|_| Interno("json_invalido"))?;
    let eh_v2 = arquivo.file_name().and_then(|n| n.to_str()) == Some("config.json");
    if !dados.is_object() {
        // A configuração precisa ser um objeto.
        return Err(Interno("formato_inesperado"));
    }
    if nucleo_config::versao(&dados) < nucleo_config::VERSAO_ATUAL && eh_v2 {
        dados = migrar_config_no_arquivo(&arquivo, &dados);
    }
    let mut config = nucleo_config::normalizar(&dados).map_err(|_| Interno("config_invalida"))?;
    let texto = texto_regras(c, &config);
    let fontes = CatalogoArquivos::novo(&fontes_catalogo(&config), &c.catalogo, &c.raiz);
    let locais: Vec<Value> = fontes
        .pastas_de_skills()
        .iter()
        .map(|p| json!([c.relativa(p), p.to_string_lossy()]))
        .collect();
    if let Some(interna) = config.as_object_mut() {
        objeto_mut(interna, "regras").insert("texto".into(), json!(texto));
        interna.insert("locais_skills".into(), Value::Array(locais));
        interna.insert("comando_execucao".into(), json!(c.comando_execucao()));
        interna.insert("comando_relatorio".into(), json!(c.comando("relatorio")));
        let arquivos = crate::segredos::arquivos(c);
        // Skills do usuário que valem sempre (ex.: já acionadas por uma regra global): ficam fora
        // do classificador em todos os projetos, sem mexer na configuração versionada de nenhum.
        let nomes = crate::segredos::lista(FORA_DO_CLASSIFICADOR_ENV, &arquivos);
        if !nomes.is_empty() {
            let mut fora = campo(
                &Value::Object(interna.clone()),
                "skills_fora_do_classificador",
            )
            .as_array()
            .cloned()
            .unwrap_or_default();
            for nome in nomes {
                if !fora.iter().any(|f| f.as_str() == Some(nome.as_str())) {
                    fora.push(json!(nome));
                }
            }
            interna.insert("skills_fora_do_classificador".into(), Value::Array(fora));
        }
        let envs: Vec<String> = arquivos
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        interna.insert("arquivos_env".into(), json!(envs));
    }
    Ok(config)
}

/// Grava a v2 no lugar da v1, guardando a v1 em `<arquivo>.v1.bak` (só a primeira).
pub fn migrar_config_no_arquivo(caminho: &Path, dados: &Value) -> Value {
    let v2 = nucleo_config::migrar_v1_para_v2(dados);
    let nome = caminho
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.json");
    let backup = caminho.with_file_name(format!("{nome}.v1.bak"));
    let _ = (|| -> std::io::Result<()> {
        if !backup.exists() {
            fs::write(
                &backup,
                format!("{}\n", crate::armazem::texto_json(dados, 2)),
            )?;
        }
        gravar_json_recuo(caminho, &v2, 2)
    })();
    v2
}

pub fn ler_modo(c: &Caminhos, config: &Value) -> String {
    status::ler_modo(c, config)
}

pub fn regras_no_inicio(config: &Value) -> bool {
    verdadeiro(campo(campo(config, "regras"), "no_inicio"))
}

/// Texto das regras do projeto (extensão `regras_projeto`): o `regras.arquivo` da configuração
/// (relativo a ela) e, se ele faltar ou estiver vazio, `regras.md` na pasta de estado. A segunda
/// opção atende o projeto com configuração anterior à chave e o projeto sem configuração, que lê
/// o modelo do plugin (regras vazias): os dois ficariam sem regras em silêncio.
fn texto_regras(c: &Caminhos, config: &Value) -> String {
    if !extensao_ativa(config, "regras_projeto") {
        return String::new();
    }
    let da_config = campo(campo(config, "regras"), "arquivo")
        .as_str()
        .filter(|n| !n.is_empty())
        .map(|nome| {
            c.config
                .as_ref()
                .and_then(|p| p.parent())
                .unwrap_or(&c.home)
                .join(nome)
        });
    da_config
        .into_iter()
        .chain([c.estado.join("regras.md")])
        .filter_map(|arquivo| fs::read_to_string(arquivo).ok())
        .map(|texto| strip(&texto).to_string())
        .find(|texto| !texto.is_empty())
        .unwrap_or_default()
}

pub fn regras_de_inicio(config: &Value, modo: &str) -> String {
    if matches!(modo, "off" | "sombra") {
        return String::new();
    }
    let mut partes =
        vec!["[regras do projeto — início da sessão; valem para todas as mensagens]".to_string()];
    let texto = texto_das_regras(config);
    if !texto.is_empty() {
        partes.push(texto);
    }
    if modo == "on" {
        partes.push(regra_delegacao(config));
    } else {
        partes.push(regra_relatorio(config));
    }
    partes.push(regra_entrega_inicio(config));
    partes.join("\n")
}

/// Regras para o `SessionStart` (chamado pela continuidade); marca a sessão.
pub fn regras_para_sessao(c: &Caminhos, sid: &str, source: &Value) -> String {
    // Configuração inválida: nada de regras; `roteador validar` mostra o motivo.
    let Ok(config) = carregar_config(c) else {
        return String::new();
    };
    let modo = ler_modo(c, &config);
    if !regras_no_inicio(&config) || matches!(modo.as_str(), "off" | "sombra") {
        return String::new();
    }
    let texto = regras_de_inicio(&config, &modo);
    let em = escrever_iso(agora());
    let source = source.clone();
    atualizar_sessao(c, Some(sid), |s| {
        s.insert(
            "regras".into(),
            json!({"modo": modo, "em": em, "source": source}),
        );
    });
    texto
}

// ------------------------------------------------------- estado por sessão
pub fn sid_valido(sid: &str) -> bool {
    let mut chars = sid.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphanumeric())
        && sid.len() <= 128
        && sid
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn arquivo_sessao(c: &Caminhos, sid: Option<&str>) -> Option<PathBuf> {
    let sid = sid.filter(|s| sid_valido(s))?;
    Some(c.estado.join("sessoes").join(format!("{sid}.json")))
}

pub fn ler_sessao(c: &Caminhos, sid: Option<&str>) -> Option<Value> {
    ler_json(&arquivo_sessao(c, sid)?)
}

/// Lê, aplica `mudar` e grava a sessão sob a trava. Erro de E/S é ignorado.
pub fn atualizar_sessao<F>(c: &Caminhos, sid: Option<&str>, mudar: F)
where
    F: FnOnce(&mut Map<String, Value>),
{
    let Some(arq) = arquivo_sessao(c, sid) else {
        return;
    };
    let _ = (|| -> std::io::Result<()> {
        let _trava = travar(&c.estado.join("sessoes.lock"), Duration::from_secs(2))?;
        let mut estado = ler_json(&arq)
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_else(|| {
                let mut m = Map::new();
                m.insert("sid".into(), json!(sid));
                m
            });
        mudar(&mut estado);
        estado.insert("atualizado_em".into(), json!(escrever_iso(agora())));
        gravar_json(&arq, &Value::Object(estado))
    })();
}

/// Tarefa corrente da sessão (`sessoes/<sid>.json`), se válida.
pub fn tarefa_corrente(c: &Caminhos, sid: &str) -> Option<String> {
    if sid.is_empty() {
        return None;
    }
    ler_sessao(c, Some(sid))
        .and_then(|s| {
            s.get("tarefa_corrente")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .filter(|t| valido(t))
}

fn registrar_sessao(c: &Caminhos, registro: &Map<String, Value>, status: &str) {
    let mut resumo = Map::new();
    for k in CAMPOS_SESSAO {
        if let Some(v) = registro.get(k).filter(|v| !v.is_null()) {
            resumo.insert(k.into(), v.clone());
        }
    }
    let resumo = Value::Object(resumo);
    let sid = registro.get("session_id").and_then(Value::as_str);
    atualizar_sessao(c, sid, |estado| {
        estado.insert("ultima".into(), resumo.clone());
        if registro
            .get("nivel_final")
            .and_then(Value::as_str)
            .is_some_and(|n| ORDEM.contains(&n))
        {
            estado.insert("ultima_roteada".into(), resumo.clone());
        }
        estado.insert("status".into(), json!(status));
        let injetado = registro
            .get("injetado")
            .and_then(Value::as_str)
            .unwrap_or("");
        if let Some(skill) = registro.get("skill").filter(|s| verdadeiro(s)) {
            if ["caminho", "delegacao+caminho", "direto+caminho"]
                .iter()
                .any(|p| injetado.starts_with(p))
            {
                let indicadas = roteador_nucleo::json::lista_mut(estado, "skills_indicadas");
                if !indicadas.contains(skill) {
                    indicadas.push(skill.clone());
                }
            }
        }
        if registro.get("regras_injetadas").is_some_and(verdadeiro) {
            estado.insert(
                "regras".into(),
                json!({"modo": registro.get("modo"), "em": registro.get("horario")}),
            );
        }
        if let Some(t) = registro
            .get("tarefa_id")
            .and_then(Value::as_str)
            .filter(|t| valido(t))
        {
            estado.insert("tarefa_corrente".into(), json!(t));
        }
    });
}

/// Últimos 64 kB do log, como texto.
fn cauda_log(c: &Caminhos) -> Option<String> {
    let mut arq = fs::File::open(c.estado.join("decisoes.jsonl")).ok()?;
    let tamanho = arq.seek(SeekFrom::End(0)).ok()?;
    arq.seek(SeekFrom::Start(tamanho.saturating_sub(65_536)))
        .ok()?;
    let mut bytes = Vec::new();
    arq.read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn roteada(d: &Value) -> bool {
    campo(d, "nivel_final")
        .as_str()
        .is_some_and(|n| ORDEM.contains(&n))
}

/// Última decisão da sessão; sem sessão gravada, a última do log (64 kB).
pub fn ler_ultima_decisao(c: &Caminhos, sid: Option<&str>, so_roteadas: bool) -> Option<Value> {
    let sessao = sid.and_then(|s| ler_sessao(c, Some(s)));
    if let Some(s) = sessao.filter(|s| s.get("ultima").is_some()) {
        let v = campo(
            &s,
            if so_roteadas {
                "ultima_roteada"
            } else {
                "ultima"
            },
        )
        .clone();
        return (!v.is_null()).then_some(v);
    }
    let texto = cauda_log(c)?;
    for linha in splitlines(strip(&texto)).iter().rev() {
        let Ok(d) = serde_json::from_str::<Value>(linha) else {
            continue;
        };
        if campo(&d, "atalho").as_str() == Some("retorno_interno") {
            continue;
        }
        if so_roteadas && !roteada(&d) {
            continue;
        }
        if sid.is_none() || campo(&d, "session_id").as_str() == sid {
            return Some(d);
        }
    }
    None
}

/// O contexto da sessão foi descartado (compactação ou `/clear`): a instrução completa de cada
/// skill volta a ser enviada na próxima indicação.
pub fn esquecer_skills(c: &Caminhos, sid: &str) {
    if !c.estado.is_dir() {
        return;
    }
    atualizar_sessao(c, Some(sid), |s| {
        s.insert("skills_indicadas".into(), json!([]));
    });
}

fn skill_ja_indicada(c: &Caminhos, sid: &str, skill: &str) -> bool {
    // A lista gravada, mesmo vazia, prevalece sobre o log.
    if let Some(s) = ler_sessao(c, Some(sid))
        .filter(|s| s.get("ultima").is_some() || s.get("skills_indicadas").is_some())
    {
        return campo(&s, "skills_indicadas")
            .as_array()
            .is_some_and(|l| l.iter().any(|x| x.as_str() == Some(skill)));
    }
    let Some(texto) = cauda_log(c) else {
        return false;
    };
    splitlines(&texto).iter().any(|linha| {
        serde_json::from_str::<Value>(linha).is_ok_and(|d| {
            campo(&d, "session_id").as_str() == Some(sid)
                && campo(&d, "skill").as_str() == Some(skill)
        })
    })
}

fn registrar(c: &Caminhos, config: &Value, registro: &Map<String, Value>) {
    let max = numero(campo(config, "log_max_bytes"))
        .map(|n| n as u64)
        .unwrap_or(5_242_880);
    let _ = fs::create_dir_all(&c.estado);
    let _ = acrescentar_jsonl(
        &c.estado.join("decisoes.jsonl"),
        &Value::Object(registro.clone()),
        max,
    );
}

pub fn gravar_status(c: &Caminhos, texto: &str) {
    let _ = fs::create_dir_all(&c.estado).and_then(|_| {
        fs::write(
            c.estado.join("status.txt"),
            format!("{}{texto}\n", rotulo_maquina()),
        )
    });
}

// --------------------------------------------------------------- atalhos
fn re(padrao: &'static str, celula: &'static OnceLock<Option<Regex>>) -> Option<&'static Regex> {
    celula.get_or_init(|| Regex::new(padrao).ok()).as_ref()
}

fn re_atalho() -> Option<&'static Regex> {
    static C: OnceLock<Option<Regex>> = OnceLock::new();
    re(
        r"(?i)^\s*(#(?:rapido|padrao|profundo)|\$[a-z0-9][a-z0-9_.:-]*)\s+",
        &C,
    )
}

fn re_atalho_tarefa() -> Option<&'static Regex> {
    static C: OnceLock<Option<Regex>> = OnceLock::new();
    re(r"^\s*@(T-[A-Za-z0-9-]+)\b\s*", &C)
}

/// Skill escrita pelo usuário: o nome completo ou, se só uma o tiver, o nome sem o plugin
/// (`$pdf` para `anthropic-skills:pdf`). Cópias só contam quando nenhuma outra serve.
fn skill_pelo_nome(
    skills: &Map<String, Value>,
    explicitas: &Map<String, Value>,
    escrito: &str,
) -> Option<String> {
    let mut nomes = skills.keys().chain(explicitas.keys());
    if let Some(k) = nomes.find(|k| k.to_lowercase() == escrito) {
        return Some(k.clone());
    }
    let (copias, manuais): (Vec<_>, Vec<_>) = explicitas.iter().partition(|(_, l)| {
        campo(l, "motivo")
            .as_str()
            .is_some_and(|m| m.starts_with(catalogo::COPIA))
    });
    let curto = |k: &&String| {
        k.rsplit_once(':')
            .is_some_and(|(_, n)| n.to_lowercase() == escrito)
    };
    let principais: Vec<&String> = skills
        .keys()
        .chain(manuais.into_iter().map(|(k, _)| k))
        .filter(curto)
        .collect();
    let achadas = if principais.is_empty() {
        copias.into_iter().map(|(k, _)| k).filter(curto).collect()
    } else {
        principais
    };
    match achadas.as_slice() {
        [uma] => Some((*uma).clone()),
        _ => None,
    }
}

/// Remove `#nivel` e `$skill` do início; devolve (texto, nível, skill).
fn ler_atalhos(
    prompt: &str,
    config: &Value,
    skills: &Map<String, Value>,
    explicitas: &Map<String, Value>,
) -> (String, Option<String>, Option<String>) {
    let mut por_atalho: Vec<(String, String)> = Vec::new();
    if let Some(niveis) = campo(config, "niveis").as_object() {
        for (k, v) in niveis {
            // `{v["atalho"]: k}`: o último nível com o mesmo atalho vence.
            let atalho = texto_simples(campo(v, "atalho"));
            por_atalho.retain(|(a, _)| a != &atalho);
            por_atalho.push((atalho, k.clone()));
        }
    }
    let (mut nivel, mut skill) = (None, None);
    let mut texto = format!("{prompt} ");
    for _ in 0..2 {
        // Sem `#`/`$` depois dos espaços iniciais o regex não casa: nem o compila.
        if !texto.trim_start().starts_with(['#', '$']) {
            break;
        }
        let Some(m) = re_atalho().and_then(|r| r.captures(&texto)) else {
            break;
        };
        let token = m
            .get(1)
            .map(|g| g.as_str().to_lowercase())
            .unwrap_or_default();
        let fim = m.get(0).map(|g| g.end()).unwrap_or(0);
        if let Some(nome) = token.strip_prefix('#') {
            nivel = por_atalho
                .iter()
                .find(|(a, _)| a == nome)
                .map(|(_, k)| k.clone());
        } else if let Some(nome) = skill_pelo_nome(skills, explicitas, &token[1..]) {
            skill = Some(nome);
        } else {
            break;
        }
        texto = texto[fim..].to_string();
    }
    (strip(&texto).to_string(), nivel, skill)
}

/// `@T-AAAAMMDD-NNNN` no início força a tarefa; devolve (texto sem o atalho, id).
fn ler_atalho_tarefa(c: &Caminhos, texto: &str) -> (String, Option<String>) {
    let candidato = texto.trim_start().starts_with("@T-");
    if let Some(m) = candidato
        .then(re_atalho_tarefa)
        .flatten()
        .and_then(|r| r.captures(texto))
    {
        let id = m.get(1).map(|g| g.as_str()).unwrap_or("");
        if valido(id) && tarefas::ler(&c.tarefas, id).is_some() {
            let fim = m.get(0).map(|g| g.end()).unwrap_or(0);
            return (strip(&texto[fim..]).to_string(), Some(id.to_string()));
        }
    }
    (texto.to_string(), None)
}

/// Stub de skill expandido: `<!-- stub-skill:<nome> -->` no início, depois de outros
/// comentários HTML.
fn stub_skill(texto: &str) -> Option<String> {
    let mut resto = texto.trim_start_matches(espaco);
    loop {
        let corpo = resto.strip_prefix("<!--")?;
        let interno = corpo.trim_start_matches(espaco);
        if let Some(nome_e_resto) = interno.strip_prefix("stub-skill:") {
            let corrida = nome_e_resto
                .find(|ch: char| !(ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-'))
                .unwrap_or(nome_e_resto.len());
            // `[a-z0-9-]+` com recuo: o nome cede hífens finais para fechar o `-->`.
            for fim in (1..=corrida).rev() {
                if nome_e_resto[fim..]
                    .trim_start_matches(espaco)
                    .starts_with("-->")
                {
                    return Some(nome_e_resto[..fim].to_string());
                }
            }
        }
        // Comentário qualquer: pula até o primeiro `-->` e os espaços seguintes.
        let fim = corpo.find("-->")?;
        resto = corpo[fim + 3..].trim_start_matches(espaco);
    }
}

// ------------------------------------------------------------- perguntas
fn criterios_choice(itens: &Map<String, Value>, limite: usize) -> Value {
    let mut m = Map::new();
    for (nome, desc) in itens {
        let texto = match desc {
            v if verdadeiro(v) => texto_simples(v),
            _ => nome.clone(),
        };
        m.insert(nome.clone(), json!(fatiar(&texto, limite)));
    }
    Value::Object(m)
}

/// Exemplos da pergunta de nível: os neutros e os de `classificador.exemplos` (por nível, até 8
/// textos curtos), para o projeto dizer o que é difícil nele.
fn exemplos(config: &Value, nivel: &str, neutros: &[&str]) -> Value {
    let do_projeto = campo(campo(campo(config, "classificador"), "exemplos"), nivel);
    let do_projeto = do_projeto
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(strip)
        .filter(|t| !t.is_empty())
        .take(8)
        .map(|t| fatiar(t, 120));
    json!(neutros
        .iter()
        .copied()
        .chain(do_projeto)
        .collect::<Vec<_>>())
}

pub fn montar_perguntas(
    c: &Caminhos,
    config: &Value,
    cat: &Value,
    elegiveis: &Map<String, Value>,
    anterior: Option<&Value>,
    abertas: &[Value],
) -> Map<String, Value> {
    let mut p = Map::new();
    p.insert("nivel".into(), json!({
        "type": "choice",
        "instructions": "How demanding is the software engineering request in `mensagem` for the project described in `projeto`? Judge the work needed, not the tone.",
        "criteria": {
            "simples": {"what": "Small, localized change or quick factual question",
                        "examples": exemplos(config, "simples", &["change a text, label or color", "rename something", "tweak one file", "where is X defined?"])},
            "rotina": {"what": "Common feature or task following existing patterns, in one layer",
                       "examples": exemplos(config, "rotina", &["new screen or page", "new handler or test following the existing pattern", "write docs"])},
            "dificil": {"what": "Hard, risky or cross-cutting work",
                        "examples": exemplos(config, "dificil", &["bug with unknown cause", "change spanning several languages or services", "API or data contract change",
                                     "database migration, RLS or multi-tenant isolation", "concurrency, idempotency, debounce",
                                     "security", "deploy or VPS infrastructure", "AI engine behavior", "planning or architecture"])},
        },
    }));
    p.insert(
        "especialista".into(),
        json!({
            "type": "choice",
            "instructions": "Which specialist agent should do the work requested in `mensagem`?",
            "criteria": criterios_choice(&selecao::agentes(&objeto(campo(cat, "especialistas"))), 400),
        }),
    );
    p.insert("risco".into(), json!({
        "type": "noul",
        "instructions": "Could carrying out the request in `mensagem` break something that already works in the project?",
        "criteria": {"true": "The change touches working behavior, shared code, contracts, data or deploy",
                     "false": "Read-only, isolated or purely additive work"},
    }));
    p.insert("entregavel_texto".into(), json!({
        "type": "noul",
        "instructions": "Is the deliverable of `mensagem` a text for the user to read (analysis, plan, explanation, review report, prompt) rather than a change to code or files?",
        "criteria": {"true": "The user wants to read an answer or document",
                     "false": "The user wants code, config or files changed"},
    }));
    for (i, (lote, limite)) in selecao::lotes(elegiveis).iter().enumerate() {
        let mut criterios = objeto(&criterios_choice(lote, *limite));
        criterios.insert(
            "nenhuma".into(),
            json!("No listed skill applies: the request needs no specialized procedure"),
        );
        p.insert(selecao::nome_do_lote(i), json!({
            "type": "choice",
            "instructions": "Which skill (a written procedure) should guide the work requested in `mensagem`? Pick a skill only when the user asks to carry out the activity that the skill describes. Answering a question, explaining a concept or making a small edit needs no skill: choose `nenhuma`.",
            "criteria": criterios,
        }));
    }
    if !abertas.is_empty() {
        let mut criterios = Map::new();
        for a in abertas {
            let id = texto_simples(campo(a, "id"));
            let titulo = match campo(a, "titulo") {
                v if verdadeiro(v) => texto_simples(v),
                _ => String::new(),
            };
            let pedido = tarefas::ler(&c.tarefas, &id)
                .map(|t| match campo(&t, "pedido") {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    outro => texto_simples(outro),
                })
                .unwrap_or_default();
            criterios.insert(id, json!(format!("{titulo} — {}", fatiar(&pedido, 300))));
        }
        criterios.insert(
            "nova".into(),
            json!("A new request, unrelated to the open tasks listed"),
        );
        p.insert("tarefa".into(), json!({
            "type": "choice",
            "instructions": "Which open task does `mensagem` continue or confirm (e.g. 'yes', 'go on', 'commit it', an adjustment to that task)? Choose `nova` when it starts a new, unrelated subject.",
            "criteria": criterios_choice(&criterios, 400),
        }));
    }
    if anterior.is_some_and(verdadeiro) {
        p.insert("continuacao".into(), json!({
            "type": "noul",
            "instructions": "Does `mensagem` continue or confirm the task in `tarefa_anterior` (e.g. 'yes', 'go on', 'commit it', an adjustment to what was just done) instead of starting a new subject?",
            "criteria": {"true": "Follow-up, confirmation or adjustment of the previous task",
                         "false": "A new, unrelated request"},
        }));
    }
    p
}

// ------------------------------------------------------------- contexto
/// Regra que acompanha cada mensagem: lembrete (regras no início) ou o texto das regras.
fn regra(config: &Value) -> String {
    if regras_no_inicio(config) {
        LEMBRETE_REGRAS.to_string()
    } else {
        texto_das_regras(config)
    }
}

fn s(d: &Map<String, Value>, chave: &str) -> String {
    texto_simples(d.get(chave).unwrap_or(&Value::Null))
}

fn v<'a>(d: &'a Map<String, Value>, chave: &str) -> &'a Value {
    d.get(chave).unwrap_or(&Value::Null)
}

/// `continuar`: inclui a linha que manda continuar com o subagente da tarefa.
fn contexto_para_claude(
    modo: &str,
    d: &Map<String, Value>,
    ja_indicada: bool,
    config: &Value,
    continuar: bool,
) -> String {
    let skill = v(d, "skill")
        .as_str()
        .filter(|x| !x.is_empty())
        .map(str::to_string);
    let skill = skill.or_else(|| verdadeiro(v(d, "skill")).then(|| s(d, "skill")));
    let onde = onde_ficam_as_skills(config);
    let da_ferramenta = skill
        .as_deref()
        .is_some_and(|k| uso_da_skill(config, k).0.is_some());
    let mut regra_txt = regra(config);
    if modo == "skills" {
        if verdadeiro(v(d, "tarefa_id")) {
            let t = s(d, "tarefa_id");
            regra_txt = format!(
                "[tarefa] {t} (use `--tarefa {t}` em `{}` `iniciar`).\n{regra_txt}",
                comando_execucao(config)
            );
        }
        let Some(skill) = skill else {
            return regra_txt;
        };
        if ja_indicada {
            return format!(
                "[seletor de skill] A skill `{skill}` já foi indicada nesta sessão; continue \
                 seguindo-a.\n{regra_txt}"
            );
        }
        let instrucao = instrucao_da_skill(config, &skill, "Leia e siga", "Invoque");
        if da_ferramenta {
            return format!(
                "[seletor de skill] Skill indicada: `{skill}`. {instrucao} antes de responder; se \
                 ela não couber no pedido ou não estiver disponível, siga sem ela.\n{regra_txt}"
            );
        }
        return format!(
            "[seletor de skill] Skill indicada: `{skill}`. {instrucao} antes de \
             responder. Skills citadas por ela ficam em {onde}.\n{regra_txt}"
        );
    }
    let sim = |chave: &str| {
        if verdadeiro(v(d, chave)) {
            "sim"
        } else {
            "não"
        }
    };
    let mut linhas = vec![
        "[roteador] Decisão para esta mensagem:".to_string(),
        format!(
            "- nível: {} · modelo: {} · especialista: {}",
            s(d, "nivel_final"),
            s(d, "modelo"),
            s(d, "especialista")
        ),
        format!(
            "- retomar: {} · entregável em texto: {}{}",
            sim("retomar"),
            sim("entregavel_texto"),
            if verdadeiro(v(d, "tarefa_id")) {
                format!(" · tarefa: {}", s(d, "tarefa_id"))
            } else {
                String::new()
            }
        ),
        format!(
            "- skill: {}",
            skill.clone().unwrap_or_else(|| "nenhuma".into())
        ),
    ];
    if verdadeiro(v(d, "falha")) {
        linhas.push(format!(
            "- o Jev falhou ({}); decisão de segurança aplicada.",
            s(d, "falha")
        ));
    }
    linhas.push(REGRA_COORDENADOR.into());
    let (agente, papel) = delegado(config, &s(d, "especialista"));
    if regras_no_inicio(config) {
        linhas.push(format!(
            "Se delegar, use `{agente}` com `model: {}` (bloco [delegação] do início).",
            s(d, "modelo")
        ));
        linhas.extend(papel);
        if let Some(k) = &skill {
            linhas.push(format!(
                "Quem executar {} antes de começar.",
                instrucao_da_skill(config, k, "lê e segue", "invoca")
            ));
        }
        if continuar && verdadeiro(v(d, "retomar")) {
            linhas.push(
                "É continuação: se delegar, prefira SendMessage ao subagente desta tarefa.".into(),
            );
        }
        linhas.push(regra_txt);
        return linhas.join("\n");
    }
    linhas.push(format!(
        "Se delegar, use o subagente `{agente}` com `model: {}`. P{DELEGUE_LONGO}. {EVIDENCIA}",
        s(d, "modelo")
    ));
    linhas.extend(papel);
    if let Some(k) = &skill {
        let instrucao = instrucao_da_skill(config, k, "ler e seguir", "invocar");
        linhas.push(if da_ferramenta {
            format!("Quem executar deve {instrucao} antes de começar.")
        } else {
            format!(
                "Quem executar deve {instrucao} antes de começar; skills citadas por \
                 ela ficam em {onde}."
            )
        });
    }
    if verdadeiro(v(d, "tarefa_id")) {
        linhas.push(format!(
            "Repasse ao subagente `tarefa: {}` (ele usa em `{} iniciar --tarefa`).",
            s(d, "tarefa_id"),
            comando_execucao(config)
        ));
    }
    if continuar && verdadeiro(v(d, "retomar")) {
        linhas.push(
            "É continuação: se delegar e já houver subagente desta tarefa, continue com SendMessage em vez de abrir outro."
                .into(),
        );
    }
    linhas.push(ao_final(config));
    let r = regra(config);
    if !r.is_empty() {
        linhas.push(r);
    }
    linhas.join("\n")
}

// ------------------------------------------------------------- retomada
fn anterior_da_tarefa(tarefa: &Value) -> Map<String, Value> {
    let dec = campo(tarefa, "decisao");
    let mut m = Map::new();
    m.insert("nivel_final".into(), campo(dec, "nivel").clone());
    m.insert("especialista".into(), campo(dec, "especialista").clone());
    m.insert("skill".into(), campo(dec, "skill").clone());
    let mensagem = match campo(tarefa, "titulo") {
        t if verdadeiro(t) => t.clone(),
        _ => json!(""),
    };
    m.insert("mensagem".into(), mensagem);
    m
}

fn modelo_do_nivel(config: &Value, nivel: &str) -> Result<Value, Interno> {
    config
        .get("niveis")
        .and_then(|n| n.get(nivel))
        .and_then(|n| n.get("modelo"))
        .cloned()
        .ok_or(Interno("config_incompleta"))
}

fn decisao_de_continuidade_base(
    config: &Value,
    anterior: Option<&Value>,
    despacho: Option<&Value>,
) -> Result<Map<String, Value>, Interno> {
    let anterior_v = anterior.cloned().unwrap_or_else(|| json!({}));
    let nivel_em_falha = campo(config, "nivel_em_falha")
        .as_str()
        .unwrap_or("rotina")
        .to_string();
    let nivel_anterior = anterior
        .filter(|a| verdadeiro(a))
        .and_then(|a| campo(a, "nivel_final").as_str())
        .filter(|n| ORDEM.contains(n))
        .map(str::to_string);
    let skill_ant = campo(&anterior_v, "skill").clone();
    let motivo_skill = if verdadeiro(&skill_ant) {
        json!("continuidade")
    } else {
        Value::Null
    };
    // `#rapido` e afins vencem o piso, também na retomada.
    let nivel_pedido =
        nivel_anterior.is_some() && campo(&anterior_v, "escalada").as_str() == Some("manual");
    let mut d = Map::new();
    if nivel_pedido {
        d.insert("escalada".into(), json!("manual"));
    }
    if let Some(desp) = despacho.filter(|x| verdadeiro(campo(x, "subagent_type"))) {
        let do_despacho = politica::nivel_do_modelo(config, campo(desp, "model").as_str());
        let nivel = nivel_anterior
            .or(do_despacho.map(str::to_string))
            .unwrap_or(nivel_em_falha);
        d.insert("nivel_final".into(), json!(nivel));
        d.insert("modelo".into(), modelo_do_nivel(config, &nivel)?);
        // Papel lido do arquivo: o despacho só mostra o `general-purpose` que o assumiu.
        let papel = campo(&anterior_v, "especialista");
        let assumido = campo(desp, "subagent_type").as_str() == Some("general-purpose")
            && papel
                .as_str()
                .is_some_and(|p| delegado(config, p).1.is_some());
        let especialista = if assumido {
            papel
        } else {
            campo(desp, "subagent_type")
        };
        d.insert("especialista".into(), especialista.clone());
        // Modelo despachado igual ao piso não muda o nível da tarefa; qualquer outro diz o nível.
        let mut com_piso = d.clone();
        politica::aplicar_modelo_minimo(config, &mut com_piso);
        match do_despacho {
            Some(n) if com_piso.get("modelo") != Some(campo(desp, "model")) => {
                d.insert("nivel_final".into(), json!(n));
                d.insert("modelo".into(), modelo_do_nivel(config, n)?);
            }
            None if nivel_pedido => {}
            _ => d = com_piso,
        }
        d.insert("skill".into(), skill_ant);
        d.insert("skill_motivo".into(), motivo_skill);
        d.insert("retomar".into(), json!(true));
        d.insert(
            "entregavel_texto".into(),
            campo(&anterior_v, "entregavel_texto").clone(),
        );
        d.insert("herdou_de".into(), json!("despacho"));
        d.insert("despacho_agent_id".into(), campo(desp, "agent_id").clone());
        return Ok(d);
    }
    if let Some(nivel) = nivel_anterior {
        let a = &anterior_v;
        d.insert("nivel_final".into(), json!(nivel));
        d.insert("modelo".into(), modelo_do_nivel(config, &nivel)?);
        let esp = match campo(a, "especialista") {
            e if verdadeiro(e) => e.clone(),
            _ => json!("general-purpose"),
        };
        d.insert("especialista".into(), esp);
        d.insert("skill".into(), skill_ant);
        d.insert("skill_motivo".into(), motivo_skill);
        d.insert("retomar".into(), json!(true));
        d.insert(
            "entregavel_texto".into(),
            campo(a, "entregavel_texto").clone(),
        );
        d.insert("herdou_de".into(), campo(a, "horario").clone());
        if !nivel_pedido {
            politica::aplicar_modelo_minimo(config, &mut d);
        }
        return Ok(d);
    }
    d.insert("nivel_final".into(), json!(nivel_em_falha));
    d.insert("modelo".into(), modelo_do_nivel(config, &nivel_em_falha)?);
    d.insert("especialista".into(), json!("general-purpose"));
    d.insert("skill".into(), Value::Null);
    d.insert("skill_motivo".into(), Value::Null);
    d.insert("retomar".into(), json!(true));
    d.insert("entregavel_texto".into(), Value::Null);
    d.insert("herdou_de".into(), Value::Null);
    Ok(d)
}

fn decisao_de_continuidade(
    config: &Value,
    anterior: Option<Value>,
    despacho: Option<&Value>,
    tarefa: Option<&Value>,
) -> Result<Map<String, Value>, Interno> {
    let Some(tarefa) = tarefa else {
        return decisao_de_continuidade_base(config, anterior.as_ref(), despacho);
    };
    let da_tarefa = anterior_da_tarefa(tarefa);
    let mut anterior = anterior;
    let usa = campo(&Value::Object(da_tarefa.clone()), "nivel_final")
        .as_str()
        .is_some_and(|n| ORDEM.contains(&n))
        || verdadeiro(v(&da_tarefa, "especialista"));
    if usa {
        let mut base = anterior
            .as_ref()
            .filter(|a| verdadeiro(a))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        // O nível pedido numa mensagem de outra tarefa, ou já trocado, não vale para esta.
        let mesma = base.get("tarefa_id") == Some(campo(tarefa, "id"))
            && base.get("nivel_final") == da_tarefa.get("nivel_final");
        if !mesma {
            base.remove("escalada");
        }
        for (k, val) in da_tarefa {
            if verdadeiro(&val) {
                base.insert(k, val);
            }
        }
        anterior = Some(Value::Object(base));
    }
    let mut d = decisao_de_continuidade_base(config, anterior.as_ref(), despacho)?;
    d.insert("tarefa_id".into(), campo(tarefa, "id").clone());
    d.insert("tarefa_titulo".into(), campo(tarefa, "titulo").clone());
    let subagentes: Vec<Value> = campo(tarefa, "subagentes")
        .as_array()
        .map(|l| {
            let inicio = l.len().saturating_sub(5);
            l[inicio..]
                .iter()
                .filter(|x| verdadeiro(campo(x, "agent_id")))
                .map(|x| {
                    json!({"agent_id": campo(x, "agent_id"), "agent_type": campo(x, "agent_type"),
                           "estado": campo(x, "estado")})
                })
                .collect()
        })
        .unwrap_or_default();
    d.insert("subagentes".into(), Value::Array(subagentes));
    if v(&d, "herdou_de").as_str() != Some("despacho") {
        d.insert("herdou_de".into(), json!("tarefa"));
    }
    Ok(d)
}

/// `limite` gravado pela continuidade (despacho e tarefa que pararam), ou vazio.
fn limite_da_continuidade(c: &Caminhos, sid: &str, origem: Option<&str>) -> Map<String, Value> {
    let Some(estado) = fs::read_to_string(c.continuidade.join("estado.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    else {
        return Map::new();
    };
    let Some(sessoes) = campo(&estado, "sessoes").as_object() else {
        return Map::new();
    };
    for chave in [Some(sid), origem] {
        let Some(k) = chave.filter(|k| !k.is_empty()) else {
            continue;
        };
        if let Some(Value::Object(lim)) = sessoes.get(k).map(|s| campo(s, "limite")) {
            let lim_v = Value::Object(lim.clone());
            if verdadeiro(campo(&lim_v, "despacho")) || verdadeiro(campo(&lim_v, "tarefa_id")) {
                return lim.clone();
            }
        }
    }
    Map::new()
}

fn linha_tarefa_retomada(d: &Map<String, Value>) -> String {
    if !verdadeiro(v(d, "tarefa_id")) {
        return String::new();
    }
    let mut texto = format!("[tarefa] A retomada é da tarefa {}", s(d, "tarefa_id"));
    if verdadeiro(v(d, "tarefa_titulo")) {
        texto.push_str(&format!(" ({})", s(d, "tarefa_titulo")));
    }
    let subagentes = v(d, "subagentes").as_array().cloned().unwrap_or_default();
    if !subagentes.is_empty() {
        let lista: Vec<String> = subagentes
            .iter()
            .map(|x| {
                let tipo = match campo(x, "agent_type") {
                    t if verdadeiro(t) => texto_simples(t),
                    _ => "?".into(),
                };
                format!("`{}` ({tipo})", texto_simples(campo(x, "agent_id")))
            })
            .collect();
        let lista = lista.join(", ");
        if verdadeiro(v(d, "fork")) {
            texto.push_str(&format!(
                ". Subagentes dela, na sessão original: {lista}; abra um novo com o mesmo especialista"
            ));
        } else {
            texto.push_str(&format!(
                ". Subagentes dela: {lista}; retome-os com SendMessage pelo agent_id antes de abrir outro"
            ));
        }
    }
    texto + "."
}

fn contexto_de_continuidade(modo: &str, d: &Map<String, Value>, config: &Value) -> String {
    let tarefa = linha_tarefa_retomada(d);
    if modo == "on" {
        let mut partes = vec![
            contexto_para_claude("on", d, false, config, true),
            instrucao_retomada(config),
        ];
        if !tarefa.is_empty() {
            partes.push(tarefa);
        }
        return partes.join("\n");
    }
    let mut partes = Vec::new();
    if !tarefa.is_empty() {
        partes.push(tarefa);
    }
    if verdadeiro(v(d, "skill")) {
        let k = s(d, "skill");
        partes.push(format!(
            "[seletor de skill] Continue seguindo a skill `{k}` ({}).",
            match uso_da_skill(config, &k) {
                (Some(_), _) => "ferramenta Skill".to_string(),
                (None, caminho) => format!("`{}`", caminho.unwrap_or_default()),
            }
        ));
    }
    partes.push(instrucao_retomada(config));
    partes.push(regra(config));
    partes.join("\n")
}

// ------------------------------------------------------- entrega contínua
fn anexar_entrega_continua(
    c: &Caminhos,
    contexto: String,
    d: &Map<String, Value>,
    registro: &mut Map<String, Value>,
    config: &Value,
) -> String {
    if !extensao_ativa(config, "entrega_continua") {
        return contexto;
    }
    let skill = match campo(
        campo(campo(config, "extensoes"), "entrega_continua"),
        "skill",
    ) {
        k if verdadeiro(k) => texto_simples(k),
        _ => SKILL_ENTREGA.into(),
    };
    if !locais_skills(config)
        .iter()
        .any(|(_, pasta)| pasta.join(&skill).join("SKILL.md").is_file())
    {
        return contexto;
    }
    let entregavel = v(d, "entregavel_texto");
    let em_execucao = entregavel != &json!(false)
        && extensao_ativa(config, "execucao")
        && !execucao::ativas(&c.execucao).is_empty();
    if !(entregavel == &json!(false) || em_execucao) {
        return contexto;
    }
    let linha = if regras_no_inicio(config) {
        linha_curta(config, &skill)
    } else {
        linha_completa(config, &skill)
    };
    registro.insert("entrega_continua".into(), json!(true));
    if contexto.is_empty() {
        linha
    } else {
        format!("{contexto}\n{linha}")
    }
}

fn com_regras_se_faltam(
    c: &Caminhos,
    config: &Value,
    modo: &str,
    sid: &str,
    registro: &mut Map<String, Value>,
    contexto: String,
) -> String {
    if !regras_no_inicio(config) || matches!(modo, "off" | "sombra") || contexto.is_empty() {
        return contexto;
    }
    let sessao = ler_sessao(c, Some(sid)).unwrap_or(Value::Null);
    if campo(campo(&sessao, "regras"), "modo").as_str() == Some(modo) {
        return contexto;
    }
    registro.insert("regras_injetadas".into(), json!(true));
    format!("{}\n{contexto}", regras_de_inicio(config, modo))
}

// ------------------------------------------------------------- tarefas
fn decisao_da_tarefa(d: &Map<String, Value>) -> Value {
    let entregavel = match v(d, "entregavel_texto") {
        Value::Null => Value::Null,
        e if verdadeiro(e) => json!("texto"),
        _ => json!("codigo"),
    };
    let mut m = Map::new();
    for (k, val) in [
        ("nivel", v(d, "nivel_final").clone()),
        ("modelo", v(d, "modelo").clone()),
        ("especialista", v(d, "especialista").clone()),
        ("skill", v(d, "skill").clone()),
        ("entregavel", entregavel),
    ] {
        if !val.is_null() {
            m.insert(k.into(), val);
        }
    }
    Value::Object(m)
}

struct Escolha {
    tarefa: Option<Value>,
    motivo: Value,
    confianca: Value,
}

fn nome_motivo(m: Motivo) -> &'static str {
    match m {
        Motivo::Atalho => "atalho",
        Motivo::Falha => "falha",
        Motivo::Escolha => "escolha",
        Motivo::Nova => "nova",
    }
}

fn escolher_tarefa(
    c: &Caminhos,
    config: &Value,
    respostas: &Map<String, Value>,
    abertas: &[Value],
    forcada: Option<&str>,
    em_falha: Option<&str>,
) -> Escolha {
    let corrente = em_falha.filter(|id| {
        tarefas::ler(&c.tarefas, id).is_some_and(|t| {
            !campo(&t, "estado")
                .as_str()
                .is_some_and(|e| tarefas::FINAIS.contains(&e))
        })
    });
    let ids: Vec<String> = abertas
        .iter()
        .map(|a| texto_simples(campo(a, "id")))
        .collect();
    let resposta = respostas.get("tarefa").cloned().unwrap_or(Value::Null);
    let escolhida = campo(&resposta, "choice");
    let confianca = numero(campo(&resposta, "confidence"));
    let limiar = numero(campo(campo(config, "limiares"), "tarefa_min"))
        .unwrap_or(nucleo_tarefas::LIMIAR_ESCOLHA);
    let (tid, motivo, conf) = nucleo_tarefas::escolher(
        &ids,
        escolhida.as_str(),
        confianca,
        limiar,
        forcada,
        corrente,
    );
    let tarefa = tid.as_deref().and_then(|t| tarefas::ler(&c.tarefas, t));
    if tid.is_some() && tarefa.is_none() {
        return Escolha {
            tarefa: None,
            motivo: json!("nova"),
            confianca: Value::Null,
        };
    }
    Escolha {
        tarefa,
        motivo: json!(nome_motivo(motivo)),
        confianca: conf.map(|x| json!(x)).unwrap_or(Value::Null),
    }
}

/// `relatorios.lembrete` (padrão: ligado).
pub fn lembrete_ligado(config: &Value) -> bool {
    campo(campo(config, "relatorios"), "lembrete").as_bool() != Some(false)
}

/// `HEAD` e um resumo do `git status` do projeto, para saber depois se a tarefa o mudou. De cada
/// arquivo pendente entram também o tamanho e a data: um arquivo já sujo pode mudar de novo. O
/// estado do roteador fica de fora. Prazo curto (roda dentro do gancho); `None` fora de um
/// repositório.
pub fn foto_do_repositorio(c: &Caminhos) -> Option<Value> {
    let args = [
        "status",
        "--porcelain=v2",
        "--branch",
        "--untracked-files=all",
        "-z",
    ];
    let saida = crate::execucao::git(&c.projeto, &args, 1)?;
    // Os caminhos são relativos à raiz do repositório, que pode estar acima do projeto.
    let raiz = c
        .projeto
        .ancestors()
        .find(|p| p.join(".git").exists())
        .unwrap_or(&c.projeto);
    let mut head = "";
    // FNV-1a: estável entre versões do motor, ao contrário do `DefaultHasher`.
    let mut resumo: u64 = 0xcbf2_9ce4_8422_2325;
    for linha in saida.split('\0') {
        if let Some(h) = linha.strip_prefix("# branch.oid ") {
            head = h;
        }
        if linha.starts_with("# ") {
            continue;
        }
        // Campos antes do caminho, pelo tipo da entrada.
        let campos = match linha.as_bytes().first() {
            Some(b'?') => 1,
            Some(b'1') => 8,
            Some(b'2') => 9,
            Some(b'u') => 10,
            _ => 0,
        };
        let arq = raiz.join(linha.splitn(campos + 1, ' ').last().unwrap_or(""));
        if arq.starts_with(&c.estado) {
            continue;
        }
        let marca = std::fs::symlink_metadata(&arq)
            .ok()
            .filter(|m| !m.is_dir())
            .map(|m| {
                let quando = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
                format!("{} {}", m.len(), quando.map_or(0, |d| d.as_nanos()))
            })
            .unwrap_or_default();
        for b in linha.bytes().chain(*b"\n").chain(marca.bytes()) {
            resumo = (resumo ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    Some(json!({"head": head, "status": format!("{resumo:016x}")}))
}

#[allow(clippy::too_many_arguments)]
fn aplicar_tarefa(
    c: &Caminhos,
    config: &Value,
    escolha: &Escolha,
    texto: &str,
    sid: &str,
    d: &Map<String, Value>,
    nivel_forcado: bool,
) -> Vec<(&'static str, Value)> {
    let mut campos = vec![
        ("tarefa_motivo", escolha.motivo.clone()),
        ("tarefa_confianca", escolha.confianca.clone()),
    ];
    let decisao = decisao_da_tarefa(d);
    let sessao = (!sid.is_empty()).then_some(sid);
    let resultado = match &escolha.tarefa {
        Some(t) => {
            let id = texto_simples(campo(t, "id"));
            // Sem resposta do classificador a decisão da tarefa fica como estava; só muda o nível
            // que o usuário pediu.
            let decisao = if !verdadeiro(v(d, "falha")) {
                Some(decisao)
            } else if nivel_forcado && !v(d, "nivel_final").is_null() {
                let mut atual = objeto(campo(t, "decisao"));
                atual.insert("nivel".into(), v(d, "nivel_final").clone());
                atual.insert("modelo".into(), v(d, "modelo").clone());
                Some(Value::Object(atual))
            } else {
                None
            };
            tarefas::tocar(&c.tarefas, &id, sessao, decisao.as_ref(), "mensagem")
                .map(|_| vec![("tarefa_id", json!(id))])
        }
        None => tarefas::criar(
            &c.tarefas,
            texto,
            sessao,
            &decisao,
            tarefas::OpcoesCriar {
                repositorio: lembrete_ligado(config)
                    .then(|| foto_do_repositorio(c))
                    .flatten(),
                ..Default::default()
            },
        )
        .map(|nova| {
            vec![
                ("tarefa_id", campo(&nova, "id").clone()),
                ("tarefa_nova", json!(true)),
            ]
        }),
    };
    match resultado {
        Ok(extra) => campos.extend(extra),
        Err(_) => {
            campos.push(("tarefa_id", Value::Null));
            campos.push(("tarefa_falha", json!(true)));
        }
    }
    campos
}

pub fn skills_elegiveis(config: &Value, skills: &Map<String, Value>) -> Map<String, Value> {
    let prefixos: Vec<String> = campo(config, "skills_fora_do_jev_prefixos")
        .as_array()
        .map(|l| l.iter().map(texto_simples).collect())
        .unwrap_or_default();
    let fora: Vec<String> = campo(config, "skills_fora_do_classificador")
        .as_array()
        .map(|l| l.iter().map(texto_simples).collect())
        .unwrap_or_default();
    skills
        .iter()
        .filter(|(k, _)| {
            // `plugin:skill` também sai pelo nome curto.
            let curto = k.rsplit_once(':').map_or(k.as_str(), |(_, n)| n);
            !prefixos
                .iter()
                .any(|p| k.starts_with(p.as_str()) || curto.starts_with(p.as_str()))
                && !fora.iter().any(|f| f == *k || f == curto)
        })
        .map(|(k, val)| (k.clone(), val.clone()))
        .collect()
}

/// Fase PREVC em andamento (extensão `prevc`), lida do `status.yaml` do dotcontext.
fn fase_ativa(arquivo: &Path) -> Option<String> {
    let texto = fs::read_to_string(arquivo).ok()?;
    let fase = Regex::new(r"(?m)^\s*current_phase:\s*([PREVC])\b")
        .ok()?
        .captures(&texto)?
        .get(1)?
        .as_str()
        .to_string();
    let bloco = Regex::new(&format!(r"(?m)^\s{{2}}{fase}:\s*\n((?:\s{{4}}.*\n?)+)"))
        .ok()
        .and_then(|r| {
            r.captures(&texto)
                .and_then(|m| m.get(1))
                .map(|g| g.as_str().to_string())
        });
    let status = bloco.and_then(|b| {
        Regex::new(r"status:\s*([\w-]+)").ok().and_then(|r| {
            r.captures(&b)
                .and_then(|m| m.get(1))
                .map(|g| g.as_str().to_string())
        })
    });
    if status.is_some_and(|s| {
        ["completed", "filled", "skipped"]
            .iter()
            .any(|p| s.starts_with(p))
    }) {
        return None;
    }
    Some(fase)
}

// ------------------------------------------------------------------ fluxo
fn juntar(
    base: &Map<String, Value>,
    extra: Vec<(&str, Value)>,
    d: &Map<String, Value>,
) -> Map<String, Value> {
    let mut r = base.clone();
    for (k, val) in extra {
        r.insert(k.into(), val);
    }
    for (k, val) in d {
        r.insert(k.clone(), val.clone());
    }
    r
}

/// Decide para uma mensagem: (registro, additionalContext). No modo `sombra`, a decisão completa
/// vai só para o registro (`injetado: sombra`), para o `avaliar --sombra` comparar depois.
pub fn processar(
    c: &Caminhos,
    entrada: &Value,
    config: &Value,
    inicio: Instant,
) -> Result<(Map<String, Value>, String), Interno> {
    let (mut registro, contexto) = decidir_mensagem(c, entrada, config, inicio)?;
    if registro.get("modo").and_then(Value::as_str) != Some("sombra") {
        return Ok((registro, contexto));
    }
    if registro.contains_key("injetado") {
        registro.insert("injetado".into(), json!("sombra"));
    }
    Ok((registro, String::new()))
}

/// Assunto novo em conversa grande: sugere outra sessão, uma vez por sessão.
fn aviso_de_sessao_nova(c: &Caminhos, config: &Value, entrada: &Value, sid: &str) -> String {
    let avisada =
        ler_sessao(c, Some(sid)).is_some_and(|s| verdadeiro(campo(&s, "sessao_nova_avisada_em")));
    if avisada {
        return String::new();
    }
    let Some(tokens) = economia::conversa_grande(config, entrada) else {
        return String::new();
    };
    atualizar_sessao(c, Some(sid), |s| {
        s.insert(
            "sessao_nova_avisada_em".into(),
            json!(escrever_iso(agora())),
        );
    });
    format!(
        "\n[sessão] Assunto novo em uma conversa de {} mil tokens, relidos a cada resposta. Faça o \
pedido normalmente e, no fim, sugira ao usuário em uma linha abrir outra sessão para este assunto \
(`/clear` ou uma sessão nova). Este aviso não se repete.",
        tokens / 1000
    )
}

fn decidir_mensagem(
    c: &Caminhos,
    entrada: &Value,
    config: &Value,
    inicio: Instant,
) -> Result<(Map<String, Value>, String), Interno> {
    let modo = ler_modo(c, config);
    let prompt = match campo(entrada, "prompt") {
        p if verdadeiro(p) => texto_simples(p),
        _ => String::new(),
    };
    let sid = match campo(entrada, "session_id") {
        x if verdadeiro(x) => texto_simples(x),
        _ => String::new(),
    };
    let agora_s = agora();
    let mut base = Map::new();
    base.insert("horario".into(), json!(escrever_iso(agora_s)));
    base.insert("session_id".into(), json!(sid));
    base.insert("modo".into(), json!(modo));
    base.insert("mensagem".into(), json!(fatiar(&mascarar(&prompt), 200)));
    let texto = strip(&prompt).to_string();
    if PREFIXOS_RETORNO_INTERNO
        .iter()
        .any(|p| texto.starts_with(p))
    {
        return Ok((
            juntar(
                &base,
                vec![("atalho", json!("retorno_interno"))],
                &Map::new(),
            ),
            String::new(),
        ));
    }
    if modo == "off" {
        return Ok((
            juntar(&base, vec![("atalho", json!("off"))], &Map::new()),
            String::new(),
        ));
    }
    let corrente = tarefa_corrente(c, &sid);
    if texto.starts_with(">>") {
        return Ok((
            juntar(
                &base,
                vec![("atalho", json!("direto")), ("tarefa_id", json!(corrente))],
                &Map::new(),
            ),
            String::new(),
        ));
    }
    let cat = catalogo::catalogo(c, config, Some(entrada));
    let explicitas = catalogo::skills_explicitas(&cat);
    let mut locais = objeto(campo(&cat, "locais_skills"));
    locais.extend(explicitas.clone());
    let mut config = config.clone();
    if let Some(m) = config.as_object_mut() {
        m.insert(
            "catalogo_da_mensagem".into(),
            json!({"locais_skills": locais,
                   "indisponiveis": catalogo::skills_indisponiveis(&cat),
                   "locais_agentes": campo(&cat, "locais_agentes")}),
        );
    }
    let config = &config;
    if texto.starts_with(MARCA_CONTINUIDADE) {
        let mut anterior = (!sid.is_empty())
            .then(|| ler_ultima_decisao(c, Some(&sid), true))
            .flatten();
        let origem = std::env::var("ROTEADOR_CONTINUIDADE_ORIGEM")
            .ok()
            .filter(|o| !o.is_empty());
        if anterior.is_none() {
            if let Some(o) = origem.as_deref().filter(|o| *o != sid) {
                anterior = ler_ultima_decisao(c, Some(o), true);
            }
        }
        let limite = limite_da_continuidade(c, &sid, origem.as_deref());
        let despacho = limite.get("despacho").filter(|x| x.is_object()).cloned();
        let mut tarefa = limite
            .get("tarefa_id")
            .and_then(Value::as_str)
            .filter(|t| valido(t))
            .and_then(|t| tarefas::ler(&c.tarefas, t));
        if tarefa.is_none() {
            if let Some(t) = &corrente {
                tarefa = tarefas::ler(&c.tarefas, t);
            }
        }
        let mut d = decisao_de_continuidade(config, anterior, despacho.as_ref(), tarefa.as_ref())?;
        tirar_skill_indisponivel(config, &mut d);
        if origem.as_deref().is_some_and(|o| o != sid) {
            d.insert("fork".into(), json!(true));
        }
        let mut registro = juntar(
            &base,
            vec![("atalho", json!("continuidade")), ("jev_ms", Value::Null)],
            &d,
        );
        registro.insert(
            "injetado".into(),
            json!(format!(
                "{}retomada+regra",
                if modo == "on" { "delegacao+" } else { "" }
            )),
        );
        if let Some(t) = &tarefa {
            let sessao = (!sid.is_empty()).then_some(sid.as_str());
            tarefas::tocar(
                &c.tarefas,
                &texto_simples(campo(t, "id")),
                sessao,
                None,
                "retomada",
            )?;
        }
        let contexto = contexto_de_continuidade(&modo, &d, config);
        let contexto = anexar_entrega_continua(c, contexto, &d, &mut registro, config);
        let contexto = com_regras_se_faltam(c, config, &modo, &sid, &mut registro, contexto);
        return Ok((registro, contexto));
    }
    let skills = objeto(campo(&cat, "skills"));
    let marcador = stub_skill(&texto);
    if texto.starts_with('/') || marcador.is_some() {
        let nome = match &marcador {
            Some(n) => n.clone(),
            None if texto.chars().count() > 1 => primeira_palavra(&texto[1..]).to_string(),
            None => String::new(),
        };
        let skill =
            (skills.contains_key(&nome) || explicitas.contains_key(&nome)).then(|| nome.clone());
        let motivo = if skill.is_some() {
            json!("comando")
        } else {
            Value::Null
        };
        return Ok((
            juntar(
                &base,
                vec![
                    ("atalho", json!("comando")),
                    ("comando", json!(nome)),
                    ("skill", json!(skill)),
                    ("tarefa_id", json!(corrente)),
                    ("skill_motivo", motivo),
                ],
                &Map::new(),
            ),
            String::new(),
        ));
    }

    let (texto, tarefa_forcada) = ler_atalho_tarefa(c, &texto);
    let (texto, nivel_forcado, skill_forcada) = ler_atalhos(&texto, config, &skills, &explicitas);
    let atalho = if nivel_forcado.is_some() || skill_forcada.is_some() || tarefa_forcada.is_some() {
        json!("manual")
    } else {
        Value::Null
    };
    let fase = if extensao_ativa(config, "prevc") {
        fase_ativa(&c.catalogo.join("workflow").join("status.yaml"))
    } else {
        None
    };
    let fase_skill = fase
        .as_deref()
        .and_then(|f| campo(campo(config, "fase_para_skill"), f).as_str())
        .map(str::to_string);

    let por_escolha = match campo(campo(config, "tarefas"), "modo") {
        Value::Null => true,
        m => m.as_str() == Some("escolha"),
    };
    let abertas = if por_escolha && tarefa_forcada.is_none() {
        tarefas::abertas(&c.tarefas, &sid)
    } else {
        Vec::new()
    };
    let mut anterior: Option<Value> = None;
    if !por_escolha {
        anterior = (!sid.is_empty())
            .then(|| ler_ultima_decisao(c, Some(&sid), false))
            .flatten();
        if let Some(a) = anterior.clone().filter(verdadeiro) {
            let janela_min = numero(campo(config, "janela_tarefa_anterior_min")).unwrap_or(120.0);
            let valido_ = campo(&a, "horario")
                .as_str()
                .and_then(ler_iso)
                .is_some_and(|quando| {
                    (agora_s - quando) as f64 <= janela_min * 60.0
                        && !matches!(
                            campo(&a, "atalho").as_str(),
                            Some("direto" | "comando" | "off")
                        )
                });
            if !valido_ {
                anterior = None;
            }
        }
    }

    let mut elegiveis = skills_elegiveis(config, &skills);
    if skill_forcada.is_some() || fase_skill.is_some() {
        elegiveis = Map::new();
    }
    let mut state = Map::new();
    state.insert("mensagem".into(), json!(fatiar(&mascarar(&texto), 2000)));
    state.insert(
        "projeto".into(),
        config
            .get("projeto")
            .cloned()
            .ok_or(Interno("config_incompleta"))?,
    );
    if let Some(a) = anterior.as_ref().filter(|a| verdadeiro(a)) {
        let msg = match a.get("mensagem") {
            Some(m) => m.clone(),
            None => json!(""),
        };
        state.insert(
            "tarefa_anterior".into(),
            json!({"mensagem": msg, "nivel": campo(a, "nivel_final"),
                   "especialista": campo(a, "especialista"), "skill": campo(a, "skill")}),
        );
    }
    if !abertas.is_empty() {
        let lista: Vec<Value> = abertas
            .iter()
            .map(|a| json!({"id": campo(a, "id"), "titulo": campo(a, "titulo")}))
            .collect();
        state.insert("tarefas_abertas".into(), Value::Array(lista));
    }
    let mut perguntas = montar_perguntas(c, config, &cat, &elegiveis, anterior.as_ref(), &abertas);
    if modo == "skills" {
        perguntas.retain(|k, _| {
            matches!(k.as_str(), "continuacao" | "tarefa") || selecao::pergunta_de_skill(k)
        });
    }

    let (mut respostas, jev_ms, falha) = if perguntas.is_empty() {
        (Map::new(), Value::Null, None)
    } else if crate::pausa::pausado(c) {
        (Map::new(), Value::Null, Some(crate::pausa::PAUSADO.into()))
    } else {
        let motor = classificador::escolher(config);
        let estado = Value::Object(state);
        let resultado = selecao::perguntar(
            motor.as_ref(),
            config,
            &cat,
            &elegiveis,
            &estado,
            &perguntas,
            selecao::prazo(inicio),
        );
        match &resultado {
            Ok(_) => crate::pausa::anotar(c, None),
            Err(ErroCls::Falha(motivo)) => crate::pausa::anotar(c, Some(motivo)),
            Err(ErroCls::Interno(_)) => {}
        }
        match resultado {
            Ok((r, ms)) => (r, ms, None),
            Err(ErroCls::Falha(motivo)) => (Map::new(), Value::Null, Some(motivo)),
            Err(ErroCls::Interno(nome)) => return Err(Interno(nome)),
        }
    };

    let escolha_inicial = escolher_tarefa(
        c,
        config,
        &respostas,
        &abertas,
        tarefa_forcada.as_deref(),
        if falha.is_some() {
            corrente.as_deref()
        } else {
            None
        },
    );
    let mut escolha = escolha_inicial;
    if let Some(t) = escolha
        .tarefa
        .as_ref()
        .filter(|_| por_escolha || falha.is_some())
    {
        anterior = Some(Value::Object(anterior_da_tarefa(t)));
        if let Some(conf) = numero(&escolha.confianca) {
            respostas.insert("continuacao".into(), json!({"noul": conf}));
        }
    }

    let skill_f = skill_forcada.as_deref();
    let fase_s = fase_skill.as_deref();
    let entrada_pol = politica::Entrada {
        texto: &texto,
        anterior: anterior.as_ref(),
        nivel_forcado: nivel_forcado.as_deref(),
        skill_forcada: skill_f,
        fase_skill: fase_s,
    };
    let mut d = match &falha {
        Some(motivo) => politica::decisao_de_falha(config, &json!(motivo), &entrada_pol),
        None => {
            let mut d = politica::decidir(config, &Value::Object(respostas.clone()), &entrada_pol);
            let bruto = respostas
                .get("entregavel_texto")
                .map(|r| match r {
                    Value::Object(_) => Ok(campo(r, "noul").clone()),
                    Value::Null => Err(Interno("formato_inesperado")),
                    _ => Err(Interno("formato_inesperado")),
                })
                .transpose()?
                .unwrap_or(Value::Null);
            let valor = match numero(&bruto) {
                Some(n) => json!(n > 0.5),
                None => bruto,
            };
            d.insert("entregavel_texto".into(), valor);
            d
        }
    };

    // Sem classificador e sem outra origem para a skill: as palavras da mensagem decidem.
    if falha.is_some() && s(&d, "skill_motivo") == "falha" && crate::reserva::ligada(config) {
        if let Some(skill) = crate::reserva::escolher(&texto, &elegiveis) {
            d.insert("skill".into(), json!(skill));
            d.insert("skill_motivo".into(), json!("reserva"));
        }
    }
    tirar_skill_indisponivel(config, &mut d);

    let ja = modo == "skills"
        && verdadeiro(v(&d, "skill"))
        && skill_ja_indicada(c, &sid, &s(&d, "skill"));
    if modo == "skills" {
        for chave in CAMPOS_SO_DO_MODO_ON {
            d.shift_remove(chave);
        }
    }
    if !por_escolha && escolha.tarefa.is_none() && verdadeiro(v(&d, "retomar")) {
        if let Some(t) = &corrente {
            escolha = Escolha {
                tarefa: tarefas::ler(&c.tarefas, t),
                motivo: json!("continuacao"),
                confianca: v(&d, "continuacao").clone(),
            };
        }
    }
    // Na sombra também: o registro mostra o que o `on` faria.
    let direta =
        matches!(modo.as_str(), "on" | "sombra") && economia::vale_direto(c, config, entrada, &d);
    for (k, val) in aplicar_tarefa(
        c,
        config,
        &escolha,
        &texto,
        &sid,
        &d,
        nivel_forcado.is_some(),
    ) {
        d.insert(k.into(), val);
    }
    let fase_v = json!(fase);
    let mut registro = juntar(
        &base,
        vec![("atalho", atalho), ("fase", fase_v), ("jev_ms", jev_ms)],
        &d,
    );
    let injetado = if verdadeiro(v(&d, "skill")) && !ja {
        "caminho"
    } else if ja {
        "ja_indicada"
    } else {
        "nada"
    };
    let mut injetado = format!("{injetado}+regra");
    let aviso = economia::aviso_em_andamento(c, &sid, escolha.tarefa.as_ref(), direta);
    let contexto = if direta {
        registro.insert("execucao_direta".into(), json!(true));
        let aviso = aviso.map(|a| format!("{a}\n")).unwrap_or_default();
        format!(
            "{DIRETO}\n{aviso}{}",
            contexto_para_claude("skills", &d, ja, config, true)
        )
    } else {
        // Aqui o aviso só sai se alguém não pode receber mensagem: a linha geral o contradiria.
        let continuar = aviso.is_none();
        let aviso = aviso.map(|a| format!("\n{a}")).unwrap_or_default();
        contexto_para_claude(&modo, &d, ja, config, continuar) + &aviso
    };
    if direta {
        injetado = format!("direto+{injetado}");
    } else if modo == "on" {
        injetado = format!("delegacao+{injetado}");
    }
    registro.insert("injetado".into(), json!(injetado));
    if !perguntas.is_empty() {
        let agentes = if perguntas.contains_key("especialista") {
            selecao::agentes_cortados(&objeto(campo(&cat, "especialistas"))).len()
        } else {
            0
        };
        let skills = selecao::skills_cortadas(&elegiveis).len();
        for (chave, n) in [("skills_cortadas", skills), ("agentes_cortados", agentes)] {
            if n > 0 {
                registro.insert(chave.into(), json!(n));
            }
        }
    }
    let contexto = anexar_entrega_continua(c, contexto, &d, &mut registro, config);
    let mut contexto = com_regras_se_faltam(c, config, &modo, &sid, &mut registro, contexto);
    // `corrente`: a primeira tarefa da sessão não é mudança de assunto.
    if modo != "sombra"
        && corrente.is_some()
        && falha.is_none()
        && escolha.tarefa.is_none()
        && escolha.motivo.as_str() == Some("nova")
    {
        contexto += &aviso_de_sessao_nova(c, config, entrada, &sid);
    }
    Ok((registro, contexto))
}

/// Versão do plugin: a variável, senão o manifesto ao lado do binário (como `preparar_ambiente`).
pub fn versao_plugin() -> Option<String> {
    std::env::var("ROTEADOR_VERSAO_PLUGIN")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| {
            let m = crate::caminhos::raiz_plugin()?
                .join(".claude-plugin")
                .join("plugin.json");
            ler_json(&m)
                .map(|v| texto_simples(campo(&v, "version")))
                .map(|v| if v == "nenhum" { String::new() } else { v })
        })
        .filter(|v| !v.is_empty())
}

/// Trata um `UserPromptSubmit`; devolve a saída do evento (ou nada). Nunca falha.
pub fn gancho(c: &Caminhos, entrada: &Value, inicio: Instant) -> Option<Value> {
    let resultado = (|| -> Result<Option<Value>, Interno> {
        let config = carregar_config(c)?;
        let (mut registro, contexto) = processar(c, entrada, &config, inicio)?;
        registro.insert(
            "gancho_ms".into(),
            json!(inicio.elapsed().as_millis() as u64),
        );
        registro.insert("maquina".into(), json!(maquina()));
        registro.insert("versao_motor".into(), json!(roteador_nucleo::VERSAO_MOTOR));
        if let Some(p) = versao_plugin() {
            registro.insert("versao_plugin".into(), json!(p));
        }
        registrar(c, &config, &registro);
        if registro.get("atalho").and_then(Value::as_str) != Some("retorno_interno") {
            let modo = registro
                .get("modo")
                .and_then(Value::as_str)
                .unwrap_or("skills")
                .to_string();
            let reg_v = Value::Object(registro.clone());
            let texto = status::texto_status(&config, &c.raiz, Some(&reg_v), &modo);
            gravar_status(c, &texto);
            registrar_sessao(c, &registro, &texto);
        }
        if contexto.is_empty() {
            return Ok(None);
        }
        Ok(Some(json!({"hookSpecificOutput": {
            "hookEventName": "UserPromptSubmit", "additionalContext": contexto,
        }})))
    })();
    match resultado {
        Ok(saida) => saida,
        Err(Interno(nome)) => {
            gravar_status(c, &format!("roteador: erro interno ({nome})"));
            None
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn stub_no_inicio() {
        assert_eq!(
            stub_skill("<!-- stub-skill:code-review -->\ntexto").as_deref(),
            Some("code-review")
        );
        assert_eq!(
            stub_skill("  <!-- gerado -->\n<!--stub-skill:a-b-->").as_deref(),
            Some("a-b")
        );
        assert_eq!(stub_skill("texto <!-- stub-skill:x -->"), None);
        assert_eq!(stub_skill("<!-- stub-skill:X -->"), None);
    }

    #[test]
    fn atalhos() {
        let config =
            json!({"niveis": {"simples": {"atalho": "rapido"}, "dificil": {"atalho": "profundo"}}});
        let mut skills = Map::new();
        skills.insert("code-review".into(), json!("x"));
        let (t, n, s) = ler_atalhos(
            "#PROFUNDO $code-review revise isto",
            &config,
            &skills,
            &Map::new(),
        );
        assert_eq!(
            (t.as_str(), n.as_deref(), s.as_deref()),
            ("revise isto", Some("dificil"), Some("code-review"))
        );
        let (t, n, s) = ler_atalhos("$outra coisa", &config, &skills, &Map::new());
        assert_eq!((t.as_str(), n, s), ("$outra coisa", None, None));
    }

    #[test]
    fn continuidade_respeita_o_modelo_minimo() {
        let config = json!({"niveis": {"simples": {"modelo": "a"}, "dificil": {"modelo": "c"}},
                            "modelo_minimo": {"revisor": "c"}});
        let modelo = |esp: &str| {
            let ant = json!({"nivel_final": "simples", "especialista": esp});
            decisao_de_continuidade(&config, Some(ant), None, None)
                .ok()
                .and_then(|d| d.get("modelo").cloned())
        };
        assert_eq!(modelo("revisor"), Some(json!("c")));
        assert_eq!(modelo("outro"), Some(json!("a")));
    }

    /// `#rapido` fica gravado como `escalada: manual` e vence o piso também na retomada.
    #[test]
    fn retomada_mantem_o_nivel_pedido() {
        let config = json!({"niveis": {"simples": {"modelo": "a"}, "dificil": {"modelo": "c"}},
                            "modelo_minimo": {"revisor": "c"}});
        let ant = json!({"nivel_final": "simples", "especialista": "revisor",
                         "escalada": "manual", "tarefa_id": "T-1"});
        let tarefa = |id: &str| json!({"id": id, "decisao": {"nivel": "simples", "especialista": "revisor"}});
        let desp = json!({"subagent_type": "revisor", "model": null, "agent_id": "x"});
        let (esta, outra) = (tarefa("T-1"), tarefa("T-2"));
        for (despacho, tarefa, modelo) in [
            (None, None, "a"),
            (Some(&desp), None, "a"),
            (None, Some(&esta), "a"),
            // Pedido feito em outra tarefa: vale o piso.
            (None, Some(&outra), "c"),
        ] {
            let d = decisao_de_continuidade(&config, Some(ant.clone()), despacho, tarefa)
                .ok()
                .unwrap_or_default();
            assert_eq!(
                d.get("modelo"),
                Some(&json!(modelo)),
                "{despacho:?} {tarefa:?}"
            );
        }
    }

    #[test]
    fn retomada_do_despacho_respeita_o_piso_sem_mudar_o_nivel() {
        let config = json!({"niveis": {"simples": {"modelo": "a"}, "rotina": {"modelo": "b"},
                                       "dificil": {"modelo": "c"}},
                            "modelo_minimo": {"revisor": "c"}});
        for (esp, despachado, nivel, modelo) in [
            // Despachado no piso: o nível continua o da tarefa.
            ("revisor", json!("c"), "simples", "c"),
            // Despacho sem modelo: vale o piso.
            ("revisor", Value::Null, "simples", "c"),
            // Modelo pedido abaixo do piso: respeitado.
            ("revisor", json!("a"), "simples", "a"),
            ("revisor", json!("b"), "rotina", "b"),
            // Sem piso, o modelo despachado diz o nível.
            ("outro", json!("c"), "dificil", "c"),
            ("outro", Value::Null, "simples", "a"),
        ] {
            let ant = json!({"nivel_final": "simples", "especialista": esp});
            let desp = json!({"subagent_type": esp, "model": despachado, "agent_id": "x"});
            let d = decisao_de_continuidade(&config, Some(ant), Some(&desp), None)
                .ok()
                .unwrap_or_default();
            assert_eq!(d.get("nivel_final"), Some(&json!(nivel)), "{esp} {desp}");
            assert_eq!(d.get("modelo"), Some(&json!(modelo)), "{esp} {desp}");
        }
    }
}
