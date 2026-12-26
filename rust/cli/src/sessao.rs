//! Skills e agentes que o Claude Code carregou nesta sessão, lidos da transcrição.
//!
//! Nenhum gancho recebe essa lista, mas a transcrição (`transcript_path`) a registra em anexos:
//! `skill_listing` (`names` + `content`) e `agent_listing_delta` (`addedTypes` + `addedLines`).
//! É a única fonte que vê tudo, inclusive o que não tem pasta documentada (embutidas,
//! sincronizadas do claude.ai, `--add-dir`, subpastas). O formato não é documentado: se mudar,
//! nada é achado aqui e o catálogo segue só com a descoberta em disco (`catalogo`).
//!
//! A leitura é incremental: `<estado>/catalogo_sessao/<sid>.json` guarda a posição já lida, um
//! arquivo por sessão, para duas sessões abertas não relerem a transcrição inteira a cada troca.
//! A primeira mensagem de uma sessão chega antes da lista; vale então a última lista vista no
//! projeto (`_ultima.json`).

use crate::armazem::{gravar_json, ler_json};
use roteador_nucleo::json::campo;
use serde_json::{json, Map, Value};
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;

/// Pasta do cache, dentro da de estado.
pub const PASTA: &str = "catalogo_sessao";
/// O `_` não abre um ID de sessão válido.
const ULTIMA: &str = "_ultima.json";
/// Cache único das versões até a 0.7: lido uma vez, para migrar.
const ANTIGO: &str = "catalogo_sessao.json";

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Lista {
    /// nome -> descrição; `None` quando nenhuma lista foi vista.
    pub skills: Option<Map<String, Value>>,
    pub agentes: Option<Map<String, Value>>,
    /// Agentes que já vêm no Claude Code.
    pub embutidos: Vec<String>,
    /// A lista é desta sessão (e não a última vista no projeto).
    pub atual: bool,
}

/// Separa `- nome: descrição` por nome. A descrição pode ter várias linhas, inclusive outras
/// começadas por `- `: só abre item a linha que começa com o próximo nome esperado.
fn separar(conteudo: &str, nomes: &[&str]) -> Map<String, Value> {
    let mut saida: Map<String, Value> = nomes
        .iter()
        .map(|n| ((*n).to_string(), json!("")))
        .collect();
    let (mut proximo, mut atual, mut texto) = (0, None::<&str>, String::new());
    let mut fechar = |nome: Option<&str>, texto: &mut String| {
        if let Some(n) = nome {
            saida.insert(n.to_string(), json!(texto.trim()));
        }
        texto.clear();
    };
    for linha in conteudo.lines() {
        let aberto = linha.strip_prefix("- ").and_then(|resto| {
            nomes[proximo..].iter().enumerate().find_map(|(i, nome)| {
                let r = resto.strip_prefix(nome)?;
                (r.is_empty() || r.starts_with(':')).then(|| (i, *nome, r.trim_start_matches(':')))
            })
        });
        if let Some((i, nome, resto)) = aberto {
            fechar(atual, &mut texto);
            (atual, proximo) = (Some(nome), proximo + i + 1);
            texto.push_str(resto);
        } else {
            texto.push(' ');
            texto.push_str(linha.trim());
        }
    }
    fechar(atual, &mut texto);
    saida
}

fn textos(v: &Value) -> Vec<&str> {
    v.as_array()
        .map(|l| l.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

impl Lista {
    /// Aplica um anexo: a lista inicial substitui a anterior; as seguintes somam (ou removem).
    fn aplicar(&mut self, anexo: &Value) {
        let inicial = campo(anexo, "isInitial").as_bool() == Some(true);
        match campo(anexo, "type").as_str() {
            Some("skill_listing") => {
                let nomes = textos(campo(anexo, "names"));
                if nomes.is_empty() {
                    return;
                }
                let novas = separar(campo(anexo, "content").as_str().unwrap_or(""), &nomes);
                let mapa = self.skills.get_or_insert_with(Map::new);
                if inicial {
                    mapa.clear();
                }
                mapa.extend(novas);
            }
            Some("agent_listing_delta") => {
                let mapa = self.agentes.get_or_insert_with(Map::new);
                if inicial {
                    mapa.clear();
                }
                for nome in textos(campo(anexo, "removedTypes")) {
                    mapa.shift_remove(nome);
                }
                let linhas = textos(campo(anexo, "addedLines"));
                for (i, nome) in textos(campo(anexo, "addedTypes")).into_iter().enumerate() {
                    let linha = linhas.get(i).copied().unwrap_or("");
                    let desc = linha
                        .strip_prefix("- ")
                        .and_then(|l| l.strip_prefix(nome))
                        .map(|l| l.trim_start_matches(':'))
                        .unwrap_or(linha);
                    let desc = desc.rfind(" (Tools: ").map_or(desc, |fim| &desc[..fim]);
                    mapa.insert(nome.to_string(), json!(desc.trim()));
                }
                for nome in textos(campo(anexo, "builtInTypes")) {
                    if !self.embutidos.iter().any(|e| e == nome) {
                        self.embutidos.push(nome.to_string());
                    }
                }
            }
            _ => {}
        }
    }

    fn de_json(v: &Value) -> Self {
        let mapa = |chave: &str| campo(v, chave).as_object().cloned();
        Lista {
            skills: mapa("skills"),
            agentes: mapa("agentes"),
            embutidos: textos(campo(v, "embutidos"))
                .into_iter()
                .map(str::to_string)
                .collect(),
            atual: false,
        }
    }
}

/// Lê as linhas completas a partir de `posicao`; devolve onde parou.
fn varrer(arquivo: &Path, posicao: u64, lista: &mut Lista) -> std::io::Result<u64> {
    let mut leitor = BufReader::with_capacity(1 << 16, File::open(arquivo)?);
    leitor.seek(SeekFrom::Start(posicao))?;
    let (mut fim, mut linha) = (posicao, Vec::new());
    loop {
        linha.clear();
        let lidos = leitor.read_until(b'\n', &mut linha)?;
        // Linha sem `\n`: ainda está sendo escrita; fica para a próxima leitura.
        if lidos == 0 || linha.last() != Some(&b'\n') {
            return Ok(fim);
        }
        fim += lidos as u64;
        let Ok(texto) = std::str::from_utf8(&linha) else {
            continue;
        };
        if !texto.contains("\"skill_listing\"") && !texto.contains("\"agent_listing_delta\"") {
            continue;
        }
        // Só o anexo no topo do registro conta: o mesmo texto dentro de uma mensagem ou do
        // resultado de uma ferramenta não é a lista do Claude Code.
        let Ok(registro) = serde_json::from_str::<Value>(texto) else {
            continue;
        };
        if campo(&registro, "type").as_str() == Some("attachment")
            && campo(&registro, "isSidechain").as_bool() != Some(true)
        {
            lista.aplicar(campo(&registro, "attachment"));
        }
    }
}

/// Lista desta sessão ou, antes de ela aparecer, a última vista neste projeto.
pub fn lista(estado: &Path, entrada: Option<&Value>) -> Lista {
    let pasta = estado.join(PASTA);
    let da_sessao = entrada
        .and_then(|e| campo(e, "session_id").as_str())
        .filter(|s| crate::roteador::sid_valido(s))
        .map(|s| pasta.join(format!("{s}.json")));
    let ultima = || {
        ler_json(&pasta.join(ULTIMA))
            .or_else(|| ler_json(&estado.join(ANTIGO)))
            .unwrap_or(Value::Null)
    };
    let guardado = da_sessao
        .as_ref()
        .and_then(|a| ler_json(a))
        .unwrap_or_else(ultima);
    let anterior = Lista::de_json(&guardado);
    let Some(transcricao) = entrada
        .and_then(|e| campo(e, "transcript_path").as_str())
        .filter(|t| !t.is_empty())
    else {
        return anterior;
    };
    let tamanho = std::fs::metadata(transcricao).map(|m| m.len()).unwrap_or(0);
    let posicao = campo(&guardado, "posicao").as_u64().unwrap_or(0);
    let continua =
        campo(&guardado, "transcricao").as_str() == Some(transcricao) && posicao <= tamanho;
    let (mut nova, inicio) = if continua {
        (anterior.clone(), posicao)
    } else {
        (Lista::default(), 0)
    };
    let Ok(fim) = varrer(Path::new(transcricao), inicio, &mut nova) else {
        return anterior;
    };
    if nova.skills.is_none() && nova.agentes.is_none() {
        return anterior;
    }
    if fim != inicio || !continua {
        let dados = json!({"transcricao": transcricao, "posicao": fim, "skills": nova.skills,
                           "agentes": nova.agentes, "embutidos": nova.embutidos});
        // A posição muda a cada mensagem; a última lista do projeto, só quando ela é outra.
        let igual = {
            let u = Lista::de_json(&ultima());
            u.skills == nova.skills && u.agentes == nova.agentes && u.embutidos == nova.embutidos
        };
        if !igual || da_sessao.is_none() || !pasta.join(ULTIMA).exists() {
            let _ = gravar_json(&pasta.join(ULTIMA), &dados);
        }
        if let Some(arq) = &da_sessao {
            let _ = gravar_json(arq, &dados);
        }
        let _ = std::fs::remove_file(estado.join(ANTIGO));
    }
    nova.atual = true;
    nova
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod testes {
    use super::*;
    use std::io::Write;

    fn pasta(nome: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("roteador-sessao-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn anexo(corpo: Value) -> String {
        format!("{}\n", json!({"type": "attachment", "attachment": corpo}))
    }

    #[test]
    fn separa_descricao_de_varias_linhas() {
        let m = separar(
            "- a: um\n- item da descrição\nfim\n- p:b: dois: três\n- c",
            &["a", "p:b", "c"],
        );
        assert_eq!(m["a"], "um - item da descrição fim");
        assert_eq!(m["p:b"], "dois: três");
        assert_eq!(m["c"], "");
    }

    /// Duas sessões alternadas: cada uma continua de onde parou, sem reler o começo.
    #[test]
    fn sessoes_alternadas_nao_releem_a_transcricao() {
        let p = pasta("alternadas");
        let abrir = |nome: &str| {
            let t = p.join(format!("{nome}.jsonl"));
            let lista = anexo(json!({"type": "skill_listing", "isInitial": true,
                "names": [nome], "content": format!("- {nome}: x")}));
            std::fs::write(&t, &lista).unwrap();
            let e = json!({"session_id": nome, "transcript_path": t.to_string_lossy()});
            (t, e, lista.len())
        };
        let (a, b) = (abrir("a"), abrir("b"));
        for (_, e, _) in [&a, &b] {
            assert!(lista(&p, Some(e)).atual);
        }
        // Com o começo trocado por espaços, uma releitura não acharia mais a lista.
        for (t, _, n) in [&a, &b] {
            std::fs::write(t, format!("{}\n{{}}\n", " ".repeat(n - 1))).unwrap();
        }
        for _ in 0..2 {
            for (nome, (_, e, _)) in [("a", &a), ("b", &b)] {
                let l = lista(&p, Some(e));
                assert!(l.atual && l.skills.unwrap().contains_key(nome));
            }
        }
        let _ = std::fs::remove_dir_all(&p);
    }

    #[test]
    fn cache_antigo_e_migrado() {
        let p = pasta("migrar");
        let t = p.join("t.jsonl");
        std::fs::write(&t, "{}\n{}\n").unwrap();
        let t = t.to_string_lossy().to_string();
        let antigo = json!({"transcricao": t, "posicao": 3, "skills": {"a": "A"},
                            "agentes": null, "embutidos": []});
        std::fs::write(p.join(ANTIGO), antigo.to_string()).unwrap();
        let l = lista(&p, Some(&json!({"session_id": "s", "transcript_path": t})));
        assert!(l.atual && l.skills.unwrap().contains_key("a"));
        assert!(!p.join(ANTIGO).exists());
        assert!(p.join(PASTA).join("s.json").is_file() && p.join(PASTA).join(ULTIMA).is_file());
        let _ = std::fs::remove_dir_all(&p);
    }

    #[test]
    fn lista_da_sessao_incremental_e_heranca() {
        let p = pasta("incremental");
        let t = p.join("t.jsonl");
        let entrada = json!({"transcript_path": t.to_string_lossy()});
        // Texto igual ao da lista, mas dentro de uma mensagem: ignorado.
        let falso = json!({"type": "user", "message": {"type": "skill_listing", "names": ["x"]}});
        std::fs::write(&t, format!("{falso}\n")).unwrap();
        assert_eq!(lista(&p, Some(&entrada)), Lista::default());

        let mut f = std::fs::OpenOptions::new().append(true).open(&t).unwrap();
        f.write_all(
            anexo(
                json!({"type": "skill_listing", "isInitial": true, "names": ["a", "b"],
                         "content": "- a: A\n- b: B"}),
            )
            .as_bytes(),
        )
        .unwrap();
        f.write_all(
            anexo(
                json!({"type": "agent_listing_delta", "isInitial": true, "builtInTypes": ["Plan"],
                         "addedTypes": ["Plan", "Meu"], "removedTypes": [],
                         "addedLines": ["- Plan: planeja (Tools: *)", "- Meu: faz (Tools: Read)"]}),
            )
            .as_bytes(),
        )
        .unwrap();
        let l = lista(&p, Some(&entrada));
        assert!(l.atual);
        assert_eq!(l.skills.unwrap()["b"], "B");
        assert_eq!(l.agentes.unwrap()["Meu"], "faz");
        assert_eq!(l.embutidos, ["Plan"]);

        // Acréscimo, com a última linha pela metade.
        let mais = anexo(
            json!({"type": "skill_listing", "isInitial": false, "names": ["c"], "content": "- c: C"}),
        );
        f.write_all(mais.as_bytes()).unwrap();
        f.write_all(b"{\"type\":\"attach").unwrap();
        let l = lista(&p, Some(&entrada));
        assert_eq!(l.skills.unwrap().len(), 3);

        // Sessão nova, ainda sem lista: herda a última, sem a dar como atual.
        let outra = p.join("u.jsonl");
        std::fs::write(&outra, "{}\n").unwrap();
        let l = lista(
            &p,
            Some(&json!({"transcript_path": outra.to_string_lossy()})),
        );
        assert!(!l.atual);
        assert_eq!(l.skills.unwrap().len(), 3);
        let _ = std::fs::remove_dir_all(&p);
    }
}
