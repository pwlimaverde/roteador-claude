//! Relatório de tarefa: validação dos tópicos, texto do arquivo, índice e busca. Sem I/O.

use crate::mascarar::mascarar;
use crate::texto::{colapsar_espacos, cortar, tamanho};

pub const TIPOS: [&str; 4] = ["correcao", "funcionalidade", "pesquisa", "operacao"];
pub const SITUACOES: [&str; 3] = ["concluida", "parcial", "bloqueada"];
/// Acima disto (em caracteres, só os tópicos), o comando avisa, mas grava.
pub const LIMITE_AVISO: usize = 3000;
const LIMITE_TITULO: usize = 120;
const LIMITE_SLUG: usize = 50;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Relatorio {
    pub tarefa: String,
    pub titulo: String,
    pub tipo: String,
    pub situacao: String,
    pub inicio: String,
    pub fim: String,
    pub branch: String,
    pub commits: Vec<String>,
    /// Os quatro tópicos, em markdown.
    pub corpo: String,
}

fn topicos(tipo: &str) -> [&'static str; 4] {
    let feito = if tipo == "pesquisa" {
        "O que foi descoberto"
    } else {
        "O que foi feito"
    };
    ["Objetivo", feito, "Resultado", "Pendências"]
}

/// Minúsculas e sem acentos, para comparar e buscar.
pub fn sem_acento(texto: &str) -> String {
    texto
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            outro => outro,
        })
        .collect()
}

/// `mascara-de-segredos`: só `[a-z0-9-]`, cortado em palavra inteira.
pub fn slug(titulo: &str) -> String {
    let base = sem_acento(titulo);
    let mut saida = String::new();
    for palavra in base
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|p| !p.is_empty())
    {
        if !saida.is_empty() && saida.len() + 1 + palavra.len() > LIMITE_SLUG {
            break;
        }
        if !saida.is_empty() {
            saida.push('-');
        }
        saida.extend(palavra.chars().take(LIMITE_SLUG));
    }
    if saida.is_empty() {
        "relatorio".into()
    } else {
        saida
    }
}

/// Título de uma linha, mascarado e curto.
pub fn titulo_limpo(titulo: &str) -> String {
    cortar(colapsar_espacos(&mascarar(titulo)).trim(), LIMITE_TITULO)
}

/// Confere os quatro tópicos e devolve (título em `# …`, se veio, e o corpo mascarado, com os
/// títulos no padrão). O erro diz o que falta.
pub fn validar(entrada: &str, tipo: &str) -> Result<(Option<String>, String), String> {
    let esperados = topicos(tipo);
    let modelo = esperados.map(|t| format!("`## {t}`")).join(", ");
    let mut titulo = None;
    let mut secoes: Vec<(String, String)> = Vec::new();
    let mut cerca = false;
    for linha in entrada.trim_start_matches('\u{feff}').lines() {
        let t = linha.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            cerca = !cerca;
        } else if !cerca {
            if let Some(nome) = t.strip_prefix("## ") {
                secoes.push((nome.trim().trim_end_matches(':').to_string(), String::new()));
                continue;
            }
            if let Some(nome) = t.strip_prefix("# ") {
                if titulo.is_none() && secoes.is_empty() {
                    titulo = Some(nome.trim().to_string());
                    continue;
                }
            }
        }
        match secoes.last_mut() {
            Some((_, texto)) => {
                texto.push_str(linha.trim_end());
                texto.push('\n');
            }
            None if t.is_empty() => {}
            None => {
                return Err(format!(
                    "há texto antes do primeiro tópico; use só {modelo}, nesta ordem"
                ))
            }
        }
    }
    let chaves = esperados.map(sem_acento);
    // Em pesquisa, "O que foi feito" também serve: o título sai no padrão.
    let posicao = |nome: &str| {
        let nome = sem_acento(nome);
        chaves
            .iter()
            .position(|c| *c == nome)
            .or((tipo == "pesquisa" && nome == "o que foi feito").then_some(1))
    };
    let achados: Vec<Option<usize>> = secoes.iter().map(|(n, _)| posicao(n)).collect();
    let faltam: Vec<String> = (0..4)
        .filter(|i| !achados.contains(&Some(*i)))
        .map(|i| format!("`## {}`", esperados[i]))
        .collect();
    let sobram: Vec<String> = secoes
        .iter()
        .zip(&achados)
        .filter(|(_, a)| a.is_none())
        .map(|((n, _), _)| format!("`## {}`", cortar(n, 60)))
        .collect();
    let mut problemas = Vec::new();
    if !faltam.is_empty() {
        problemas.push(format!("falta {}", faltam.join(", ")));
    }
    if !sobram.is_empty() {
        problemas.push(format!("fora do padrão: {}", sobram.join(", ")));
    }
    if problemas.is_empty() {
        if achados != [Some(0), Some(1), Some(2), Some(3)] {
            problemas.push("tópico repetido ou fora de ordem".into());
        }
        let vazios: Vec<String> = secoes
            .iter()
            .filter(|(_, texto)| texto.trim().is_empty())
            .map(|(n, _)| format!("`## {n}`"))
            .collect();
        if !vazios.is_empty() {
            problemas.push(format!("sem conteúdo: {}", vazios.join(", ")));
        }
    }
    if !problemas.is_empty() {
        return Err(format!(
            "{}; use só {modelo}, nesta ordem",
            problemas.join("; ")
        ));
    }
    let corpo = secoes
        .iter()
        .zip(esperados)
        // Mascarado por tópico: um padrão que atravessa linhas não alcança o título seguinte.
        .map(|((_, texto), nome)| {
            let texto = mascarar(texto.trim_matches('\n'));
            format!("## {nome}\n{}\n", texto.trim_end())
        })
        .collect::<Vec<_>>()
        .join("\n");
    Ok((titulo, corpo))
}

/// Tamanho dos tópicos acima do alvo.
pub fn longo_demais(corpo: &str) -> bool {
    tamanho(corpo) > LIMITE_AVISO
}

/// Valor de YAML: sem aspas só quando é claramente um texto simples.
fn yaml(texto: &str) -> String {
    const RESERVADAS: [&str; 9] = ["null", "true", "false", "yes", "no", "on", "off", "y", "n"];
    let simples = texto.starts_with(char::is_alphabetic)
        && !RESERVADAS.iter().any(|r| texto.eq_ignore_ascii_case(r))
        && !texto.ends_with(' ')
        && texto
            .chars()
            .all(|c| c.is_alphanumeric() || " _-./()".contains(c));
    if simples || texto.is_empty() {
        texto.to_string()
    } else {
        serde_json::Value::from(texto).to_string()
    }
}

/// Hash só de algarismos (ou `1e5`) seria lido como número.
fn yaml_hash(hash: &str) -> String {
    if hash.chars().all(|c| c.is_ascii_digit() || c == 'e') {
        format!("\"{hash}\"")
    } else {
        hash.to_string()
    }
}

/// O arquivo inteiro.
pub fn escrever(r: &Relatorio) -> String {
    let commits: Vec<String> = r.commits.iter().map(|h| yaml_hash(h)).collect();
    let campo = |nome: &str, valor: String| format!("{nome}: {valor}").trim_end().to_string();
    [
        "---".to_string(),
        campo("tarefa", r.tarefa.clone()),
        campo("titulo", yaml(&r.titulo)),
        campo("tipo", r.tipo.clone()),
        campo("situacao", r.situacao.clone()),
        campo("inicio", r.inicio.clone()),
        campo("fim", r.fim.clone()),
        campo("branch", yaml(&r.branch)),
        format!("commits: [{}]", commits.join(", ")),
        "---".into(),
        String::new(),
        format!("# {}", r.titulo),
        String::new(),
        r.corpo.trim_end().to_string(),
        String::new(),
    ]
    .join("\n")
}

/// Lê o que `escrever` gravou (ou `None`, se não for um relatório).
pub fn ler(texto: &str) -> Option<Relatorio> {
    let resto = texto.strip_prefix("---")?.trim_start_matches('\r');
    let (cabecalho, corpo) = resto.split_once("\n---")?;
    let mut r = Relatorio::default();
    for linha in cabecalho.lines() {
        let Some((chave, valor)) = linha.split_once(':') else {
            continue;
        };
        let valor = valor.trim();
        let texto = serde_json::from_str::<String>(valor).unwrap_or_else(|_| valor.to_string());
        match chave.trim() {
            "tarefa" => r.tarefa = texto,
            "titulo" => r.titulo = texto,
            "tipo" => r.tipo = texto,
            "situacao" => r.situacao = texto,
            "inicio" => r.inicio = texto,
            "fim" => r.fim = texto,
            "branch" => r.branch = texto,
            "commits" => {
                r.commits = valor
                    .trim_matches(['[', ']'])
                    .split(',')
                    .map(|h| h.trim().trim_matches('"').to_string())
                    .filter(|h| !h.is_empty())
                    .collect()
            }
            _ => {}
        }
    }
    let corpo = corpo.trim_start();
    let corpo = match corpo.strip_prefix("# ") {
        Some(c) => c.split_once('\n').map_or("", |(_, c)| c),
        None => corpo,
    };
    r.corpo = corpo.trim().to_string();
    (!r.tarefa.is_empty()).then_some(r)
}

/// `INDICE.md`: uma linha por relatório, do mais recente para o mais antigo. O caminho é
/// relativo à pasta dos relatórios, com `/`.
pub fn indice(itens: &[(Relatorio, String)]) -> String {
    let celula = |t: &str| {
        colapsar_espacos(t)
            .trim()
            .replace('\\', "\\\\")
            .replace('|', "\\|")
            .replace('<', "\\<")
    };
    let mut linhas = vec![
        "# Relatórios de tarefa".to_string(),
        String::new(),
        "Gerado por `roteador relatorio salvar`; não edite.".into(),
        String::new(),
        "| Data | Tarefa | Tipo | Situação | Título | Arquivo |".into(),
        "|---|---|---|---|---|---|".into(),
    ];
    for (r, caminho) in ordenados(itens) {
        linhas.push(format!(
            "| {} | {} | {} | {} | {} | [abrir]({caminho}) |",
            dia(r),
            celula(&r.tarefa),
            celula(&r.tipo),
            celula(&r.situacao),
            celula(&r.titulo)
        ));
    }
    linhas.push(String::new());
    linhas.join("\n")
}

/// `AAAA-MM-DD` do fim.
pub fn dia(r: &Relatorio) -> &str {
    r.fim.get(..10).unwrap_or(&r.fim)
}

fn ordenados(itens: &[(Relatorio, String)]) -> Vec<&(Relatorio, String)> {
    let mut lista: Vec<_> = itens.iter().collect();
    lista.sort_by(|a, b| (&b.0.fim, &b.0.tarefa).cmp(&(&a.0.fim, &a.0.tarefa)));
    lista
}

/// Relatórios que têm as palavras, sem diferenciar acentos nem maiúsculas: primeiro os que têm
/// todas; sem nenhum, os que têm mais delas. Devolve o índice em `itens` e o trecho.
pub fn buscar(
    itens: &[(Relatorio, String)],
    palavras: &[String],
    maximo: usize,
) -> Vec<(usize, String)> {
    let mut termos: Vec<String> = palavras
        .iter()
        .flat_map(|p| p.split_whitespace())
        .map(sem_acento)
        .collect();
    termos.dedup();
    // "o que foi corrigido na máscara": as palavras curtas não ajudam a achar.
    if termos.iter().any(|t| tamanho(t) > 3) {
        termos.retain(|t| tamanho(t) > 3);
    }
    if termos.is_empty() {
        return Vec::new();
    }
    let mut achados: Vec<(usize, usize, usize)> = itens
        .iter()
        .enumerate()
        .filter_map(|(i, (r, _))| {
            let titulo = sem_acento(&r.titulo);
            let tudo = sem_acento(&format!(
                "{} {} {} {} {} {} {}",
                r.titulo,
                r.tarefa,
                r.tipo,
                r.situacao,
                r.branch,
                r.commits.join(" "),
                r.corpo
            ));
            let n = termos.iter().filter(|t| tudo.contains(t.as_str())).count();
            let no_titulo = termos
                .iter()
                .filter(|t| titulo.contains(t.as_str()))
                .count();
            (n > 0).then_some((i, n, no_titulo))
        })
        .collect();
    if achados.iter().any(|a| a.1 == termos.len()) {
        achados.retain(|a| a.1 == termos.len());
    }
    achados.sort_by(|a, b| (b.1, b.2, &itens[b.0].0.fim).cmp(&(a.1, a.2, &itens[a.0].0.fim)));
    achados.truncate(maximo);
    achados
        .into_iter()
        .map(|(i, _, _)| (i, trecho(&itens[i].0.corpo, &termos)))
        .collect()
}

/// A linha com mais termos (ou a primeira do objetivo).
fn trecho(corpo: &str, termos: &[String]) -> String {
    let linhas = || {
        corpo
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
    };
    let melhor = linhas()
        .map(|l| {
            let s = sem_acento(l);
            (termos.iter().filter(|t| s.contains(t.as_str())).count(), l)
        })
        .fold((0, ""), |m, x| if x.0 > m.0 { x } else { m });
    let linha = if melhor.0 > 0 {
        melhor.1
    } else {
        linhas().next().unwrap_or("")
    };
    cortar(linha, 200)
}

#[cfg(test)]
mod testes {
    use super::*;

    const CERTO: &str = "# Título\n\n## Objetivo\nMotivo.\n\n## O que foi feito\n- **A:** b\n\n```\n## não é tópico\n```\n\n## Resultado\nPassou.\n\n## Pendencias\nNenhuma.\n";

    fn relatorio(titulo: &str) -> Relatorio {
        Relatorio {
            tarefa: "T-20261226-0005".into(),
            titulo: titulo.into(),
            tipo: "correcao".into(),
            situacao: "concluida".into(),
            inicio: "2026-12-26T14:10:00Z".into(),
            fim: "2026-12-26T14:42:00Z".into(),
            branch: "feature/exemplo".into(),
            commits: vec!["abc1234".into(), "1234567".into()],
            corpo: "## Objetivo\nMáscara nova.".into(),
        }
    }

    #[test]
    fn topicos_no_padrao() {
        let (titulo, corpo) = validar(CERTO, "correcao").unwrap_or_default();
        assert_eq!(titulo.as_deref(), Some("Título"));
        assert!(corpo.starts_with("## Objetivo\nMotivo.\n\n## O que foi feito\n"));
        assert!(corpo.contains("## não é tópico") && corpo.ends_with("## Pendências\nNenhuma.\n"));
        let (_, corpo) = validar(CERTO, "pesquisa").unwrap_or_default();
        assert!(corpo.contains("## O que foi descoberto"));
        let segredo = CERTO.replace("Passou.", "senha=hunter2fake");
        assert!(validar(&segredo, "correcao").is_ok_and(|(_, c)| !c.contains("hunter2fake")));
    }

    /// Um nome de segredo no fim de um tópico não leva junto o título do seguinte.
    #[test]
    fn mascara_nao_engole_topico() {
        for fim in ["- opção --token", "- novo campo senha:", "- o token é"] {
            let texto = CERTO.replace("Passou.", fim).replace("Motivo.", fim);
            let corpo = validar(&texto, "correcao").unwrap_or_default().1;
            for t in topicos("correcao") {
                assert!(corpo.contains(&format!("## {t}\n")), "{fim}: {corpo}");
            }
        }
    }

    #[test]
    fn erros_dizem_o_que_falta() {
        let erro = |t: &str| validar(t, "correcao").err().unwrap_or_default();
        let e = erro(&CERTO.replace("## Resultado", "## Conclusão"));
        assert!(
            e.contains("falta `## Resultado`") && e.contains("`## Conclusão`"),
            "{e}"
        );
        assert!(erro(&CERTO.replace("Motivo.", "")).contains("sem conteúdo: `## Objetivo`"));
        assert!(erro(&format!("{CERTO}\n## Objetivo\nx\n")).contains("repetido"));
        assert!(erro(&format!("Resumo.\n{CERTO}")).contains("antes do primeiro"));
        assert!(erro("").contains("`## Objetivo`, `## O que foi feito`"));
    }

    #[test]
    fn escreve_e_le_de_volta() {
        for titulo in [
            "Máscara incompleta",
            "a: \"b\" | [c] #d",
            "- x",
            "123",
            "null",
            "On",
        ] {
            let r = relatorio(titulo);
            assert_eq!(ler(&escrever(&r)), Some(r));
        }
        assert!(escrever(&relatorio("x")).contains("commits: [abc1234, \"1234567\"]"));
        assert!(escrever(&relatorio("On")).contains("titulo: \"On\"\n"));
        assert_eq!(ler("# outro arquivo"), None);
    }

    #[test]
    fn slug_e_indice() {
        assert_eq!(
            slug("Máscara de segredos: AÇÃO!"),
            "mascara-de-segredos-acao"
        );
        assert_eq!(slug("../.."), "relatorio");
        assert!(slug(&"palavra ".repeat(20)).len() <= LIMITE_SLUG);
        let t = indice(&[(relatorio("a | b\nc"), "2026/12/x.md".into())]);
        assert!(t.contains("| a \\| b c | [abrir](2026/12/x.md) |"), "{t}");
    }

    #[test]
    fn busca_sem_acento_e_com_todas_as_palavras() {
        let itens = [
            (relatorio("Máscara incompleta"), String::new()),
            (relatorio("Outra coisa"), String::new()),
        ];
        let achar = |t: &str| buscar(&itens, &[t.to_string()], 10);
        assert_eq!(achar("MASCARA incompleta").len(), 1);
        assert_eq!(
            achar("o que mudou na mascara")[0],
            (0, "Máscara nova.".into())
        );
        assert!(achar("inexistente").is_empty() && achar(" ").is_empty());
        assert_eq!(buscar(&itens, &["mascara".into()], 1).len(), 1);
    }
}
