//! Relatórios de tarefa: gravação, índice, consulta e fechamento da tarefa.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod apoio;

use apoio::Projeto;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

const TEXTO: &str = "## Objetivo\nImpedir que senhas vazem.\n\n## O que foi feito\n- **Máscara:** regra nova (`mascarar.rs`).\n\n## Resultado\nTestes passaram.\n\n## Pendências\nNenhuma.\n";

fn com_tarefa(p: &Projeto) -> String {
    p.responder(json!({
        "nivel": {"choice": "rotina", "confidence": 0.99},
        "especialista": {"choice": "general-purpose", "confidence": 0.9},
        "risco": {"noul": 0.0}}));
    p.mensagem("corrige a máscara de segredos incompleta");
    p.tarefa()
}

fn salvar(p: &Projeto, id: &str, situacao: &str, texto: &str) -> (i32, String, String) {
    let args = [
        "relatorio",
        "salvar",
        "--tarefa",
        id,
        "--tipo",
        "correcao",
        "--situacao",
        situacao,
    ];
    p.rodar(&args, texto)
}

fn arquivos(p: &Projeto) -> Vec<PathBuf> {
    let mut saida = Vec::new();
    let mut pilha = vec![p.estado().join("relatorios")];
    while let Some(d) = pilha.pop() {
        for e in fs::read_dir(d).into_iter().flatten().flatten() {
            if e.file_name() == "brutos" {
                continue;
            } else if e.path().is_dir() {
                pilha.push(e.path());
            } else if e.file_name().to_str().unwrap().starts_with("T-") {
                saida.push(e.path());
            }
        }
    }
    saida
}

fn estado(p: &Projeto, id: &str) -> String {
    let t = p.json(&format!("tarefas/{id}.json"));
    t["estado"].as_str().unwrap().to_string()
}

#[test]
fn salvar_grava_o_arquivo_e_fecha_a_tarefa() {
    let p = Projeto::com_git();
    let id = com_tarefa(&p);
    p.commit("corrige a mascara");
    let hash = p.git(&["rev-parse", "--short", "HEAD"]);
    let (codigo, caminho, erro) = salvar(&p, &id, "concluida", TEXTO);
    assert_eq!((codigo, erro.as_str()), (0, ""));
    let nome = format!("{id}-corrige-a-mascara-de-segredos-incompleta.md");
    assert!(caminho.trim().ends_with(&nome), "{caminho}");
    let texto = fs::read_to_string(p.raiz().join(caminho.trim())).unwrap();
    for trecho in [
        format!("tarefa: {id}\n"),
        "titulo: corrige a máscara de segredos incompleta\n".into(),
        "situacao: concluida\n".into(),
        "branch: main\n".into(),
        "\n## Objetivo\nImpedir".into(),
    ] {
        assert!(texto.contains(&trecho), "falta {trecho}: {texto}");
    }
    assert!(texto.contains(&hash), "{texto}");
    assert_eq!(estado(&p, &id), "concluida");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for arq in [
            arquivos(&p)[0].clone(),
            p.estado().join("relatorios/INDICE.md"),
        ] {
            assert_eq!(
                fs::metadata(arq).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
}

#[test]
fn segredo_sai_mascarado_e_fora_do_git_os_campos_ficam_vazios() {
    let p = Projeto::novo();
    let id = com_tarefa(&p);
    let texto = TEXTO.replace("Testes passaram.", "Entrei com --password hunter2fake.");
    assert_eq!(salvar(&p, &id, "concluida", &texto).0, 0);
    let gravado = fs::read_to_string(&arquivos(&p)[0]).unwrap();
    assert!(!gravado.contains("hunter2fake") && gravado.contains("<segredo>"));
    assert!(gravado.contains("\nbranch:\ncommits: []\n"), "{gravado}");
}

#[test]
fn salvar_de_novo_atualiza_o_mesmo_arquivo() {
    let p = Projeto::novo();
    let id = com_tarefa(&p);
    assert_eq!(salvar(&p, &id, "parcial", TEXTO).0, 0);
    assert_eq!(estado(&p, &id), "em_andamento");
    let arq = arquivos(&p)[0].clone();
    let antigo = fs::read_to_string(&arq).unwrap();
    let inicio = antigo.lines().find(|l| l.starts_with("inicio:")).unwrap();
    fs::write(&arq, antigo.replace(inicio, "inicio: 2020-01-02T03:04:05Z")).unwrap();
    let outro = format!("# Título | novo\n\n{TEXTO}");
    assert_eq!(salvar(&p, &id, "concluida", &outro).0, 0);
    assert_eq!(arquivos(&p), vec![arq.clone()]);
    let texto = fs::read_to_string(&arq).unwrap();
    assert!(texto.contains("inicio: 2020-01-02T03:04:05Z\n") && texto.contains("# Título | novo"));
    let indice = fs::read_to_string(p.estado().join("relatorios/INDICE.md")).unwrap();
    let linhas: Vec<&str> = indice.lines().filter(|l| l.contains(&id)).collect();
    assert_eq!(linhas.len(), 1, "{indice}");
    assert!(linhas[0].contains("Título \\| novo"), "{indice}");
    // `parcial` depois de concluída põe a tarefa de volta em andamento.
    assert_eq!(salvar(&p, &id, "bloqueada", TEXTO).0, 0);
    assert_eq!(estado(&p, &id), "em_andamento");
}

#[test]
fn topico_errado_e_tarefa_inexistente_sao_recusados() {
    let p = Projeto::novo();
    let id = com_tarefa(&p);
    let (codigo, _, erro) = salvar(&p, &id, "concluida", "## Objetivo\nx\n\n## Resumo\ny\n");
    assert_eq!(codigo, 1);
    assert!(
        erro.contains("falta") && erro.contains("## Pendências"),
        "{erro}"
    );
    assert!(arquivos(&p).is_empty());
    assert_eq!(estado(&p, &id), "em_andamento");
    let (codigo, _, erro) = salvar(&p, "T-20200101-0001", "concluida", TEXTO);
    assert!(codigo == 1 && erro.contains("não existe"), "{erro}");
    assert_eq!(salvar(&p, &id, "pronta", TEXTO).0, 2);
}

#[test]
fn texto_longo_avisa_e_grava() {
    let p = Projeto::novo();
    let id = com_tarefa(&p);
    let longo = TEXTO.replace("Testes passaram.", &"palavra ".repeat(500));
    let (codigo, _, erro) = salvar(&p, &id, "concluida", &longo);
    assert!(codigo == 0 && erro.contains("aviso"), "{erro}");
    assert_eq!(arquivos(&p).len(), 1);
}

#[test]
fn consulta_sem_acento_por_tipo_e_por_data() {
    let p = Projeto::novo();
    let id = com_tarefa(&p);
    salvar(&p, &id, "concluida", TEXTO);
    // Os brutos nunca entram na consulta.
    let brutos = p.estado().join("relatorios/brutos");
    fs::create_dir_all(&brutos).unwrap();
    let bruto = format!("---\ntarefa: {id}\ntitulo: bruto\n---\n\n## Objetivo\npalavrabruta\n");
    fs::write(brutos.join("T-x.md"), bruto).unwrap();
    let r = |args: &[&str]| p.rodar(&[&["relatorio"], args].concat(), "").1;
    let achado = r(&["buscar", "MASCARA", "Regra"]);
    assert!(
        achado.contains(&id) && achado.contains("regra nova"),
        "{achado}"
    );
    assert!(r(&["buscar", "palavrabruta"]).contains("nenhum"));
    assert_eq!(
        r(&["listar", "--dias", "30", "--tipo", "correcao"])
            .lines()
            .count(),
        1
    );
    assert!(r(&["listar", "--tipo", "pesquisa"]).contains("nenhum"));
    assert!(r(&["mostrar", &id]).contains("## Resultado"));
    assert_eq!(p.rodar(&["relatorio", "mostrar", "T-../x"], "").0, 1);
    let arq = arquivos(&p)[0].clone();
    let texto = fs::read_to_string(&arq).unwrap();
    let fim = texto.lines().find(|l| l.starts_with("fim:")).unwrap();
    fs::write(&arq, texto.replace(fim, "fim: 2020-01-02T03:04:05Z")).unwrap();
    assert!(r(&["listar", "--dias", "30"]).contains("nenhum"));
}

#[test]
fn pasta_da_configuracao_fica_no_projeto() {
    let p = Projeto::novo();
    p.config(|c| c["relatorios"]["pasta"] = json!("docs/relatorios"));
    let id = com_tarefa(&p);
    let (_, caminho, _) = salvar(&p, &id, "concluida", TEXTO);
    assert!(caminho.starts_with("docs/relatorios/"), "{caminho}");
    assert!(p.raiz().join("docs/relatorios/INDICE.md").is_file());
    for fora in ["../fora", "/tmp/fora-do-projeto"] {
        p.config(|c| c["relatorios"]["pasta"] = json!(fora));
        let (codigo, _, erro) = salvar(&p, &id, "concluida", TEXTO);
        assert!(
            codigo == 1 && erro.contains("relativa ao projeto"),
            "{erro}"
        );
        assert_eq!(p.rodar(&["validar", "--sem-chave"], "").0, 1);
    }
}

#[test]
fn num_worktree_valem_a_branch_e_os_commits_dele() {
    let p = Projeto::com_git();
    let id = com_tarefa(&p);
    let outra = p.base().join("wt");
    p.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "feature/x",
        outra.to_str().unwrap(),
    ]);
    let s = std::process::Command::new(env!("CARGO_BIN_EXE_roteador"))
        .args(["relatorio", "--projeto"])
        .arg(p.raiz())
        .args(["listar"])
        .current_dir(&outra)
        .output()
        .unwrap();
    assert!(s.status.success());
    let mut filho = std::process::Command::new(env!("CARGO_BIN_EXE_roteador"))
        .args(["relatorio", "salvar", "--tarefa", &id, "--tipo", "correcao"])
        .args(["--situacao", "concluida", "--projeto"])
        .arg(p.raiz())
        .current_dir(&outra)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut filho.stdin.take().unwrap(), TEXTO.as_bytes()).unwrap();
    assert!(filho.wait().unwrap().success());
    let texto = fs::read_to_string(&arquivos(&p)[0]).unwrap();
    assert!(texto.contains("branch: feature/x\n"), "{texto}");
}

/// `/roteador:relatorios <argumentos>` roda a linha `!` do arquivo do comando, com o binário real.
#[test]
fn comando_do_plugin_lista_busca_e_mostra() {
    let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let comando = fs::read_to_string(raiz.join("commands/relatorios.md")).unwrap();
    assert!(comando.contains("allowed-tools: Bash(roteador:*)"));
    let linha = comando
        .lines()
        .find_map(|l| l.strip_prefix("!`roteador ")?.strip_suffix('`'))
        .unwrap();
    let p = Projeto::com_git();
    let id = com_tarefa(&p);
    let texto = "## Objetivo\nCorrigir a exportação.\n## O que foi feito\nFiltro novo.\n\
                 ## Resultado\nFunciona.\n## Pendências\nNenhuma.\n";
    let (codigo, _, erro) = salvar(&p, &id, "concluida", texto);
    assert_eq!(codigo, 0, "{erro}");
    for (args, esperado) in [
        (vec!["listar", "--dias", "30"], id.as_str()),
        (vec!["buscar", "exportacao"], id.as_str()),
        (vec!["mostrar", id.as_str()], "Filtro novo."),
    ] {
        let mut linha: Vec<&str> = linha.split_whitespace().collect();
        assert_eq!(linha.pop(), Some("$ARGUMENTS"));
        linha.extend(args);
        let (codigo, saida, erro) = p.rodar(&linha, "");
        assert_eq!(codigo, 0, "{linha:?}: {erro}");
        assert!(saida.contains(esperado), "{linha:?}: {saida}");
    }
}

/// O nome curto de um comando do plugin chega ao modelo como texto comum: a documentação e as
/// mensagens usam `/roteador:<comando>`.
#[test]
fn documentacao_cita_os_comandos_com_o_prefixo() {
    let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for arquivo in [
        "README.md",
        "skills/roteador-uso/SKILL.md",
        "commands/relatorios.md",
        "commands/roteador.md",
        "commands/tarefas.md",
        "modelos/regras.md",
        "rust/cli/src/economia.rs",
        "rust/cli/src/main.rs",
    ] {
        let texto = fs::read_to_string(raiz.join(arquivo)).unwrap();
        for curto in ["/relatorios", "/tarefas", "/roteador"] {
            for fim in ["`", " "] {
                let forma = format!("`{curto}{fim}");
                assert!(!texto.contains(&forma), "{arquivo}: {forma}");
            }
        }
    }
}
