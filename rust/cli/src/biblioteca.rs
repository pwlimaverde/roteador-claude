//! Biblioteca de skills: `roteador validar` e `roteador stubs`.
//!
//! `validar` confere o que o roteador assume sem verificar: frontmatter de cada skill, nomes
//! citados na configuração, especialistas existentes, ausência de cópias da biblioteca e o
//! payload de descrições enviado ao classificador. `stubs` gera os comandos de uso manual
//! (`<raiz>/.claude/commands/<slug>.md`) apontando para a biblioteca; `stubs --check` falha se
//! algum stub estiver fora de sincronia.

use crate::caminhos::Caminhos;
use crate::catalogo::{frontmatter, CatalogoArquivos};
use crate::roteador::SKILL_ENTREGA;
use roteador_nucleo::config::{extensao_ativa, fontes_catalogo, versao};
use roteador_nucleo::json::{campo, objeto};
use roteador_nucleo::politica::nivel_do_modelo;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Teto do payload de descrições ao classificador (caracteres).
pub const TETO_PAYLOAD_PADRAO: usize = 2700;
/// Mesmo truncamento de `_criterios_choice` no roteador.
const LIMITE_DESCRICAO: usize = 400;
/// Marca dos stubs gerados.
const MARCA_GERADO: &str = "<!-- gerado por `roteador stubs`; não editar -->";
/// Um arquivo é stub gerado se tiver as duas marcas, seja qual for a versão do gerador.
const MARCAS_DE_STUB: [&str; 2] = ["<!-- gerado por ", "<!-- stub-skill:"];

/// Validação completa: (erros, avisos, payload em caracteres).
pub struct Relatorio {
    pub erros: Vec<String>,
    pub avisos: Vec<String>,
    pub payload: usize,
}

fn texto<'a>(v: &'a Value, chave: &str) -> &'a str {
    v.get(chave).and_then(Value::as_str).unwrap_or("")
}

fn lista_de_textos(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Skills citadas na configuração interna: (origem, slug).
fn slugs_da_config(config: &Value) -> Vec<(String, String)> {
    let mut citados = Vec::new();
    if let Some(regras) = config.get("pares_concorrentes").and_then(Value::as_array) {
        for (i, regra) in regras.iter().enumerate() {
            for slug in lista_de_textos(regra.get("par")) {
                citados.push((format!("pares_concorrentes[{i}].par"), slug));
            }
            let especializada = texto(regra, "especializada");
            if !especializada.is_empty() {
                citados.push((
                    format!("pares_concorrentes[{i}].especializada"),
                    especializada.to_string(),
                ));
            }
        }
    }
    if let Some(mapa) = config
        .get("skill_para_especialista")
        .and_then(Value::as_object)
    {
        for slug in mapa.keys() {
            citados.push(("skill_para_especialista".into(), slug.clone()));
        }
    }
    for chave in ["skills_com_stub", "skills_fora_do_classificador"] {
        for slug in lista_de_textos(config.get(chave)) {
            citados.push((chave.into(), slug));
        }
    }
    // Extensão desligada não usa as skills que cita.
    let fases = config
        .get("fase_para_skill")
        .filter(|_| extensao_ativa(config, "prevc"));
    if let Some(mapa) = fases.and_then(Value::as_object) {
        for (fase, slug) in mapa {
            citados.push((
                format!("fase_para_skill.{fase}"),
                slug.as_str().unwrap_or("").to_string(),
            ));
        }
    }
    citados
}

/// O mesmo catálogo que o roteador usa nas mensagens (fontes ativas e precedência).
fn catalogo(c: &Caminhos, config: &Value) -> CatalogoArquivos {
    CatalogoArquivos::novo(&fontes_catalogo(config), &c.catalogo, &c.raiz)
}

fn texto_map<'a>(m: &'a Map<String, Value>, chave: &str) -> &'a str {
    m.get(chave).and_then(Value::as_str).unwrap_or("")
}

/// Arquivos de `pasta` (não recursivo) cujo nome passa em `filtro`, em ordem.
fn arquivos_ordenados(pasta: &Path, filtro: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut saida: Vec<PathBuf> = fs::read_dir(pasta)
        .map(|entradas| {
            entradas
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    p.is_file() && p.file_name().and_then(|n| n.to_str()).is_some_and(&filtro)
                })
                .collect()
        })
        .unwrap_or_default();
    saida.sort();
    saida
}

/// Skills das fontes ativas (`<slug>` -> `SKILL.md`); a primeira fonte vence um nome repetido.
fn skills_da_biblioteca(pastas: &[PathBuf]) -> BTreeMap<String, PathBuf> {
    let mut saida = BTreeMap::new();
    for pasta in pastas {
        for entrada in fs::read_dir(pasta).into_iter().flatten().flatten() {
            let arquivo = entrada.path().join("SKILL.md");
            if let (true, Ok(nome)) = (arquivo.is_file(), entrada.file_name().into_string()) {
                saida.entry(nome).or_insert(arquivo);
            }
        }
    }
    saida
}

/// Confere as skills das fontes ativas e a configuração (`config_bruta` para a chave antiga,
/// `config` na visão interna). Não grava nada e não chama a rede.
pub fn validar(
    c: &Caminhos,
    config: &Value,
    config_bruta: &Value,
    teto_payload: usize,
) -> Relatorio {
    let fontes = catalogo(c, config);
    let skills = skills_da_biblioteca(&fontes.pastas_de_skills());
    let onde = fontes
        .pastas_de_skills()
        .iter()
        .map(|p| c.relativa(p))
        .collect::<Vec<_>>()
        .join(", ");
    let mut erros = Vec::new();
    let mut avisos = Vec::new();
    let mut descricoes: BTreeMap<String, String> = BTreeMap::new();

    for (pasta, caminho) in &skills {
        let meta = frontmatter(caminho);
        let descricao = texto_map(&meta, "description").to_string();
        if texto_map(&meta, "name").is_empty() {
            erros.push(format!("{pasta}: frontmatter sem `name`"));
        }
        if descricao.is_empty() {
            erros.push(format!("{pasta}: frontmatter sem `description`"));
        }
        let identificador = {
            let skill_slug = texto_map(&meta, "skillSlug");
            if skill_slug.is_empty() {
                texto_map(&meta, "name")
            } else {
                skill_slug
            }
        };
        if !identificador.is_empty() && identificador != pasta.as_str() {
            erros.push(format!(
                "{pasta}: `skillSlug`/`name` ({identificador}) diferente do nome da pasta"
            ));
        }
        // A de uso manual não vai ao classificador.
        if !descricao.is_empty() && !crate::descoberta::so_manual(&meta) {
            descricoes.insert(pasta.clone(), descricao);
        }
    }

    // A configuração pode citar qualquer skill ou agente achado, não só os da biblioteca.
    let cat = crate::catalogo::catalogo(c, config, None);
    let achadas = crate::roteador::objeto_de(&cat, "skills");
    let omitidas = crate::roteador::objeto_de(&cat, "skills_omitidas");
    for (origem, slug) in slugs_da_config(config) {
        // Tirar do classificador vale para o nome curto e para o que já está de fora.
        let so_tirar = origem == "skills_fora_do_classificador"
            && achadas
                .keys()
                .chain(omitidas.keys())
                .any(|k| *k == slug || k.rsplit_once(':').is_some_and(|(_, n)| n == slug));
        if skills.contains_key(&slug) || achadas.contains_key(&slug) || so_tirar {
            continue;
        }
        if origem == "skills_fora_do_classificador" {
            // Tirar uma skill que não está nesta máquina não muda nada.
            avisos.push(format!(
                "configuração {origem}: skill `{slug}` não existe nesta máquina"
            ));
        } else {
            erros.push(format!(
                "configuração {origem}: skill `{slug}` não existe em {onde}"
            ));
        }
    }

    // Na v1 a chave é lida como `skills_com_stub`; na v2 seria ignorada em silêncio.
    if versao(config_bruta) >= 2 && config_bruta.get("skills_manuais").is_some() {
        erros.push(
            "configuração: chave antiga `skills_manuais`; passe para `catalogo.com_stub` \
             (e use `catalogo.fora_do_classificador` para tirar skills do classificador)"
                .into(),
        );
    }

    let nomes = crate::roteador::objeto_de(&cat, "especialistas");
    if let Some(mapa) = config
        .get("skill_para_especialista")
        .and_then(Value::as_object)
    {
        for (slug, esp) in mapa {
            let esp = esp.as_str().unwrap_or("");
            if !nomes.contains_key(esp) {
                erros.push(format!(
                    "skill_para_especialista.{slug}: especialista `{esp}` não existe"
                ));
            }
        }
    }

    if let Some(mapa) = config.get("modelo_minimo").and_then(Value::as_object) {
        for (esp, modelo) in mapa {
            if !nomes.contains_key(esp) {
                erros.push(format!("modelo_minimo: especialista `{esp}` não existe"));
            }
            if nivel_do_modelo(config, modelo.as_str()).is_none() {
                erros.push(format!(
                    "modelo_minimo.{esp}: {modelo} não é o modelo de nenhum nível"
                ));
            }
        }
    }

    // Pasta de skills que o Claude Code lê mas que não é fonte do roteador: duas bibliotecas
    // divergem sem ninguém notar.
    let ativas = fontes.pastas_de_skills();
    for copia in [
        c.raiz.join(".claude").join("skills"),
        c.raiz.join(".agents").join("skills"),
    ] {
        // Com a descoberta, `.claude/skills` já entra no catálogo.
        let descoberta = campo(campo(config, "catalogo"), "descoberta").as_bool() != Some(false)
            && copia.starts_with(c.raiz.join(".claude"));
        if copia.exists() && !ativas.contains(&copia) && !descoberta {
            erros.push(format!(
                "cópia da biblioteca de skills encontrada: {} (fontes ativas: {onde})",
                copia.display()
            ));
        }
    }

    if extensao_ativa(config, "regras_projeto")
        && config
            .get("regras")
            .is_none_or(|r| texto(r, "texto").is_empty())
    {
        avisos.push(
            "regras do projeto vazias ou ausentes: nenhuma regra é injetada nas sessões \
             (escreva `.claude/roteador/regras.md`)"
                .into(),
        );
    }

    let projeto = texto(config, "projeto").trim();
    if projeto.is_empty() || projeto.starts_with('<') {
        avisos.push(
            "`projeto` ainda é o texto de exemplo: descreva stack e domínio na configuração, que \
             o classificador usa para julgar cada pedido"
                .into(),
        );
    }

    let prefixos = lista_de_textos(config.get("skills_fora_do_jev_prefixos"));
    let fora_do_prefixo = |slug: &str| prefixos.iter().any(|p| slug.starts_with(p.as_str()));
    // A skill de entrega contínua é anexada pelo roteador; se entrasse no classificador,
    // concorreria com a skill da tarefa.
    if descricoes.contains_key(SKILL_ENTREGA) && !fora_do_prefixo(SKILL_ENTREGA) {
        erros.push(format!(
            "{SKILL_ENTREGA}: precisa ficar fora do classificador (prefixo em skills_fora_do_jev_prefixos)"
        ));
    }
    let fora: BTreeSet<String> = lista_de_textos(config.get("skills_fora_do_classificador"))
        .into_iter()
        .collect();
    let elegiveis: Vec<(&String, &String)> = descricoes
        .iter()
        .filter(|(slug, _)| !fora_do_prefixo(slug) && !fora.contains(*slug))
        .collect();
    for (slug, descricao) in &elegiveis {
        let tamanho = descricao.chars().count();
        if tamanho > LIMITE_DESCRICAO {
            avisos.push(format!(
                "{slug}: descrição com {tamanho} caracteres; o classificador recebe só os {LIMITE_DESCRICAO} primeiros"
            ));
        }
    }
    let payload: usize = elegiveis
        .iter()
        .map(|(_, d)| d.chars().take(LIMITE_DESCRICAO).count())
        .sum();
    if payload > teto_payload {
        erros.push(format!(
            "payload de descrições ao classificador com {payload} caracteres, acima do teto {teto_payload}"
        ));
    }
    Relatorio {
        erros,
        avisos,
        payload,
    }
}

/// `roteador catalogo [--json]`: o que o roteador acha e oferece ao classificador.
pub fn comando_catalogo(c: &Caminhos, config: &Value, em_json: bool) -> i32 {
    let mut cat = crate::catalogo::catalogo(c, config, None);
    let skills = cat["skills"].as_object().cloned().unwrap_or_default();
    let elegiveis = crate::roteador::skills_elegiveis(config, &skills);
    for nome in skills.keys().filter(|k| !elegiveis.contains_key(*k)) {
        let origem = cat["locais_skills"][nome]["origem"].clone();
        cat["skills_omitidas"][nome] =
            json!({"motivo": "fora do classificador (configuração)", "origem": origem});
    }
    cat["skills"] = Value::Object(elegiveis);
    // O que passa do limite de uma consulta nunca é escolhido: aparece como cortado.
    let especialistas = cat["especialistas"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let cortadas = crate::selecao::skills_cortadas(&objeto(&cat["skills"]));
    let cortados = crate::selecao::agentes_cortados(&especialistas);
    cat["cortados"] = json!({"skills": cortadas.len(), "agentes": cortados.len()});
    for (nomes, itens, locais, omitidos) in [
        (cortadas, "skills", "locais_skills", "skills_omitidas"),
        (
            cortados,
            "especialistas",
            "locais_agentes",
            "agentes_omitidos",
        ),
    ] {
        for nome in nomes {
            if let Some(m) = cat[itens].as_object_mut() {
                m.shift_remove(&nome);
            }
            let origem = cat[locais][&nome]["origem"].clone();
            cat[omitidos][&nome] =
                json!({"motivo": "cortado pelo limite do classificador", "origem": origem});
        }
    }
    if em_json {
        println!("{}", roteador_nucleo::formato::recuado(&cat, 2));
        return 0;
    }
    for (titulo, itens, locais, omitidos) in [
        ("skills", "skills", "locais_skills", "skills_omitidas"),
        (
            "agentes",
            "especialistas",
            "locais_agentes",
            "agentes_omitidos",
        ),
    ] {
        let lista = cat[itens].as_object().cloned().unwrap_or_default();
        println!("{titulo} oferecidos ao classificador: {}", lista.len());
        for (nome, descricao) in &lista {
            let origem = cat[locais][nome]["origem"].as_str().unwrap_or("embutido");
            let descricao = match descricao.as_str().unwrap_or("") {
                "" => "(sem descrição: o classificador só vê o nome)".to_string(),
                d => cortar(d, 90),
            };
            println!("  {nome} [{origem}] {descricao}");
        }
        let n = cat["cortados"][titulo].as_u64().unwrap_or(0);
        if n > 0 {
            println!("{titulo} cortados pelo limite do classificador: {n}");
        }
        let fora = cat[omitidos].as_object().cloned().unwrap_or_default();
        if !fora.is_empty() {
            println!("{titulo} de fora: {}", fora.len());
            for (nome, o) in &fora {
                println!("  {nome}: {}", o["motivo"].as_str().unwrap_or(""));
            }
        }
        println!();
    }
    0
}

/// `roteador validar [--teto-payload N] [--sem-chave]`.
pub fn comando_validar(c: &Caminhos, config: &Value, teto: usize, sem_chave: bool) -> i32 {
    let bruta = c
        .config
        .as_ref()
        .and_then(|p| crate::armazem::ler_json(p))
        .unwrap_or(Value::Null);
    let mut relatorio = validar(c, config, &bruta, teto);
    relatorio.erros.extend(crate::segredos::mal_guardados(c));
    relatorio
        .erros
        .extend(roteador_nucleo::config::pasta_dos_relatorios(config).err());
    if !sem_chave {
        relatorio.erros.extend(crate::segredos::falta(c, config));
    }
    for aviso in &relatorio.avisos {
        println!("aviso: {aviso}");
    }
    for erro in &relatorio.erros {
        println!("ERRO: {erro}");
    }
    println!(
        "payload ao classificador: {} caracteres (teto {teto})",
        relatorio.payload
    );
    if !relatorio.erros.is_empty() {
        println!("{} erro(s)", relatorio.erros.len());
        return 1;
    }
    println!("biblioteca de skills e configuração ok");
    0
}

// ------------------------------------------------------------------ stubs

/// Corta por caracteres (não por bytes).
fn cortar(texto: &str, n: usize) -> String {
    texto.chars().take(n).collect()
}

/// Conteúdo de um stub: frontmatter com `disable-model-invocation`, apontando para a biblioteca
/// (`pasta`, relativa à raiz do projeto).
pub fn stub(slug: &str, descricao: &str, pasta: &str) -> String {
    let resumo = if descricao.chars().count() <= 250 {
        descricao.to_string()
    } else {
        format!("{}…", cortar(descricao, 247).trim_end())
    };
    let descricao_yaml = Value::String(resumo).to_string();
    [
        "---".to_string(),
        format!("description: {descricao_yaml}"),
        "disable-model-invocation: true".into(),
        "argument-hint: [detalhes opcionais]".into(),
        "---".into(),
        MARCA_GERADO.into(),
        format!("<!-- stub-skill:{slug} -->"),
        String::new(),
        format!("Leia e siga a skill `{pasta}/{slug}/SKILL.md` (biblioteca única de skills)."),
        format!("Skills referenciadas por ela estão em `{pasta}/<outra>/SKILL.md`."),
        String::new(),
        "Detalhes do usuário: $ARGUMENTS".into(),
        String::new(),
    ]
    .join("\n")
}

/// Nome do arquivo -> conteúdo de cada stub que deve existir.
fn esperados(c: &Caminhos, config: &Value) -> BTreeMap<String, String> {
    let skills = skills_da_biblioteca(&catalogo(c, config).pastas_de_skills());
    let mut stubs = BTreeMap::new();
    for slug in lista_de_textos(config.get("skills_com_stub")) {
        let meta = skills
            .get(&slug)
            .map(|p| frontmatter(p))
            .unwrap_or_default();
        let descricao = texto_map(&meta, "description");
        if descricao.is_empty() {
            eprintln!("AVISO: skill {slug} sem SKILL.md/description na biblioteca");
            continue;
        }
        stubs.insert(
            format!("{slug}.md"),
            stub(
                &slug,
                descricao,
                &crate::roteador::pasta_da_skill(config, &slug),
            ),
        );
    }
    stubs
}

fn pasta_comandos(c: &Caminhos) -> PathBuf {
    env::var("ROTEADOR_COMANDOS")
        .ok()
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| c.raiz.join(".claude").join("commands"))
}

/// Stubs gerados que saíram da lista (só os que têm a marca do gerador).
fn orfaos(pasta: &Path, gerados: &BTreeSet<String>) -> Vec<PathBuf> {
    arquivos_ordenados(pasta, |n| n.ends_with(".md"))
        .into_iter()
        .filter(|p| {
            let nome = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let conteudo = fs::read_to_string(p).unwrap_or_default();
            !gerados.contains(nome) && MARCAS_DE_STUB.iter().all(|m| conteudo.contains(m))
        })
        .collect()
}

/// `roteador stubs [--check]`.
pub fn comando_stubs(c: &Caminhos, config: &Value, check: bool) -> i32 {
    let pasta = pasta_comandos(c);
    let stubs = esperados(c, config);
    let nomes: BTreeSet<String> = stubs.keys().cloned().collect();
    if check {
        let mut problemas = Vec::new();
        for (nome, conteudo) in &stubs {
            match fs::read_to_string(pasta.join(nome)) {
                Err(_) => problemas.push(format!("falta o stub {nome}")),
                Ok(atual) if atual != *conteudo => {
                    problemas.push(format!("stub {nome} desatualizado"))
                }
                Ok(_) => {}
            }
        }
        for arq in orfaos(&pasta, &nomes) {
            problemas.push(format!(
                "stub órfão {}",
                arq.file_name().and_then(|n| n.to_str()).unwrap_or("")
            ));
        }
        for linha in &problemas {
            println!("ERRO: {linha}");
        }
        if !problemas.is_empty() {
            println!("rode `roteador stubs` e comite os stubs");
            return 1;
        }
        println!("stubs em sincronia");
        return 0;
    }
    if let Err(erro) = fs::create_dir_all(&pasta) {
        eprintln!("não foi possível criar {}: {erro}", pasta.display());
        return 1;
    }
    for (nome, conteudo) in &stubs {
        if let Err(erro) = fs::write(pasta.join(nome), conteudo) {
            eprintln!("não foi possível gravar {nome}: {erro}");
            return 1;
        }
    }
    for arq in orfaos(&pasta, &nomes) {
        if fs::remove_file(&arq).is_ok() {
            println!(
                "removido stub órfão: {}",
                arq.file_name().and_then(|n| n.to_str()).unwrap_or("")
            );
        }
    }
    println!("{} stubs gerados em {}", stubs.len(), pasta.display());
    0
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn descricao_longa_corta_por_caracteres() {
        let longa: String = "á".repeat(300);
        let s = stub("x", &longa, ".context/skills");
        // 247 caracteres + reticências, em JSON (`"…"`).
        assert!(s.contains(&format!("{}…", "á".repeat(247))));
    }

    #[test]
    fn stub_tem_marca_e_fecha_com_quebra() {
        let s = stub("bug-investigation", "investiga bugs", ".context/skills");
        assert!(s.starts_with("---\ndescription: \"investiga bugs\"\n"));
        assert!(s.contains(MARCA_GERADO));
        assert!(s.ends_with("$ARGUMENTS\n"));
    }
}
