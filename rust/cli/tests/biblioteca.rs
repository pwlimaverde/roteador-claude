//! `roteador validar` e `roteador stubs` contra bibliotecas temporárias.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use roteador_ferramentas::corpus::Temporario;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_roteador");

fn escrever(caminho: &Path, texto: &str) {
    fs::create_dir_all(caminho.parent().unwrap()).unwrap();
    fs::write(caminho, texto).unwrap();
}

/// Projeto temporário com biblioteca `.context/skills` e configuração própria.
struct Projeto {
    temp: Temporario,
}

impl Projeto {
    fn novo() -> Self {
        let temp = Temporario::novo("roteador-biblioteca-").unwrap();
        let p = Self { temp };
        p.skill(
            "alfa",
            "---\nname: alfa\ndescription: faz a coisa alfa\n---\ncorpo\n",
        );
        p.agente("especialista-x");
        // A extensão PREVC aponta para skills que este fixture não tem: fica desligada.
        p.config(
            r#"{"extensoes": {"prevc": {"ativa": false, "fase_para_skill": {}}},
                "skill_para_especialista": {"alfa": "especialista-x"}}"#,
        );
        p
    }
    fn raiz(&self) -> PathBuf {
        self.temp.0.join("projeto")
    }
    fn skill(&self, slug: &str, conteudo: &str) {
        escrever(
            &self
                .raiz()
                .join(".context/skills")
                .join(slug)
                .join("SKILL.md"),
            conteudo,
        );
    }
    fn agente(&self, nome: &str) {
        escrever(
            &self
                .raiz()
                .join(".context/agents")
                .join(format!("{nome}.md")),
            &format!("---\ntype: agent\nname: {nome}\n---\n"),
        );
    }
    /// Grava a configuração real (`modelos/config.json`) com as chaves de `sobre` por cima.
    fn config(&self, sobre: &str) {
        let base_texto = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modelos/config.json"),
        )
        .unwrap();
        let mut base: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&base_texto).unwrap();
        let sobre: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(sobre).unwrap();
        for (k, v) in sobre {
            base.insert(k, v);
        }
        escrever(
            &self.raiz().join(".claude/roteador/config.json"),
            &serde_json::to_string_pretty(&base).unwrap(),
        );
    }
    fn rodar(&self, args: &[&str]) -> (i32, String) {
        let saida = Command::new(BIN)
            .args(args)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.temp.0.join("home"))
            .env("CLAUDE_PROJECT_DIR", self.raiz())
            .env("TYPESAFE_API_KEY", "chave-de-teste")
            .env(
                "ROTEADOR_CONFIG",
                self.raiz().join(".claude/roteador/config.json"),
            )
            .env("ROTEADOR_CATALOGO", self.raiz().join(".context"))
            .output()
            .unwrap();
        let texto = format!(
            "{}{}",
            String::from_utf8_lossy(&saida.stdout),
            String::from_utf8_lossy(&saida.stderr)
        );
        (saida.status.code().unwrap_or(-1), texto)
    }
}

#[test]
fn configuracao_invalida_e_reprovada_e_nao_passa_como_ok() {
    let p = Projeto::novo();
    // Sem `projeto`, `niveis` e `limiares` a configuração não é usável.
    escrever(
        &p.raiz().join(".claude/roteador/config.json"),
        r#"{"versao": 2}"#,
    );
    let (codigo, saida) = p.rodar(&["validar"]);
    assert_eq!(codigo, 1, "{saida}");
    assert!(saida.contains("configuração inválida"), "{saida}");
    assert!(
        !saida.contains("biblioteca de skills e configuração ok"),
        "{saida}"
    );
}

#[test]
fn biblioteca_valida_passa() {
    let p = Projeto::novo();
    let (codigo, saida) = p.rodar(&["validar"]);
    assert_eq!(codigo, 0, "{saida}");
    assert!(
        saida.contains("biblioteca de skills e configuração ok"),
        "{saida}"
    );
}

#[test]
fn descricao_em_bloco_yaml_e_lida() {
    let p = Projeto::novo();
    p.skill(
        "alfa",
        "---\nname: alfa\ndescription: >\n  faz a coisa\n---\n",
    );
    let (codigo, saida) = p.rodar(&["validar"]);
    assert_eq!(codigo, 0, "{saida}");
    let (_, saida) = p.rodar(&["catalogo"]);
    assert!(saida.contains("alfa [biblioteca] faz a coisa"), "{saida}");
}

#[test]
fn sem_descricao_e_slug_diferente_da_pasta_sao_reprovados() {
    let p = Projeto::novo();
    p.skill("alfa", "---\nname: outro\n---\n");
    let (codigo, saida) = p.rodar(&["validar"]);
    assert_eq!(codigo, 1);
    assert!(saida.contains("frontmatter sem `description`"), "{saida}");
    assert!(saida.contains("diferente do nome da pasta"), "{saida}");
}

#[test]
fn slug_inexistente_na_config_e_reprovado() {
    let p = Projeto::novo();
    p.config(r#"{"catalogo": {"fontes": ["dotcontext"], "com_stub": ["fantasma"]}}"#);
    let (codigo, saida) = p.rodar(&["validar"]);
    assert_eq!(codigo, 1);
    assert!(saida.contains("skill `fantasma` não existe"), "{saida}");
}

#[test]
fn especialista_inexistente_e_reprovado() {
    let p = Projeto::novo();
    p.config(r#"{"skill_para_especialista": {"alfa": "nao-existe"}}"#);
    let (codigo, saida) = p.rodar(&["validar"]);
    assert_eq!(codigo, 1);
    assert!(
        saida.contains("especialista `nao-existe` não existe"),
        "{saida}"
    );
}

#[test]
fn modelo_minimo_invalido_e_reprovado() {
    let p = Projeto::novo();
    p.config(r#"{"modelo_minimo": {"nao-existe": "sonnet", "especialista-x": "outro"}}"#);
    let (codigo, saida) = p.rodar(&["validar"]);
    assert_eq!(codigo, 1);
    assert!(
        saida.contains("modelo_minimo: especialista `nao-existe` não existe"),
        "{saida}"
    );
    assert!(saida.contains("modelo_minimo.especialista-x"), "{saida}");
    assert!(!saida.contains("modelo_minimo.nao-existe"), "{saida}");
}

#[test]
fn chave_antiga_skills_manuais_e_reprovada() {
    let p = Projeto::novo();
    p.config(r#"{"skills_manuais": ["alfa"]}"#);
    let (codigo, saida) = p.rodar(&["validar"]);
    assert_eq!(codigo, 1);
    assert!(saida.contains("chave antiga `skills_manuais`"), "{saida}");
}

#[test]
fn payload_acima_do_teto_e_reprovado_e_descricao_longa_vira_aviso() {
    let p = Projeto::novo();
    let longa = "x".repeat(500);
    p.skill(
        "alfa",
        &format!("---\nname: alfa\ndescription: {longa}\n---\n"),
    );
    let (codigo, saida) = p.rodar(&["validar", "--teto-payload", "100"]);
    assert_eq!(codigo, 1);
    assert!(
        saida.contains("aviso: alfa: descrição com 500 caracteres"),
        "{saida}"
    );
    assert!(saida.contains("acima do teto 100"), "{saida}");
}

#[test]
fn entrega_continua_dentro_do_classificador_e_reprovada() {
    let p = Projeto::novo();
    // Sem o prefixo `entrega-` na lista de fora do classificador, a skill entra no classificador.
    p.config(r#"{"catalogo": {"fontes": ["dotcontext"], "fora_do_classificador": [], "fora_do_classificador_prefixos": [], "com_stub": []}}"#);
    p.skill(
        "entrega-continua",
        "---\nname: entrega-continua\ndescription: entrega\n---\n",
    );
    let (codigo, saida) = p.rodar(&["validar"]);
    assert_eq!(codigo, 1);
    assert!(
        saida.contains("entrega-continua: precisa ficar fora do classificador"),
        "{saida}"
    );
}

#[test]
fn stubs_geram_checam_e_detectam_orfao() {
    let p = Projeto::novo();
    p.config(r#"{"catalogo": {"fontes": ["dotcontext"], "com_stub": ["alfa"]}}"#);
    let (codigo, saida) = p.rodar(&["stubs"]);
    assert_eq!(codigo, 0, "{saida}");
    let stub = p.raiz().join(".claude/commands/alfa.md");
    let texto = fs::read_to_string(&stub).unwrap();
    assert!(texto.contains("disable-model-invocation: true"));
    assert!(texto.contains(".context/skills/alfa/SKILL.md"));

    let (codigo, saida) = p.rodar(&["stubs", "--check"]);
    assert_eq!(codigo, 0, "{saida}");
    assert!(saida.contains("stubs em sincronia"));

    // Editado à mão: o check acusa.
    fs::write(&stub, "editado\n").unwrap();
    let (codigo, _) = p.rodar(&["stubs", "--check"]);
    assert_eq!(codigo, 1);

    // Órfão com a marca do gerador: some na geração.
    let orfao = p.raiz().join(".claude/commands/velho.md");
    fs::write(
        &orfao,
        "<!-- gerado por outra-versao; não editar -->\n<!-- stub-skill:velho -->\n",
    )
    .unwrap();
    let (codigo, saida) = p.rodar(&["stubs"]);
    assert_eq!(codigo, 0, "{saida}");
    assert!(!orfao.exists(), "órfão deveria ter sido removido");
}

#[test]
fn biblioteca_so_do_claude_e_conferida_e_nao_e_copia() {
    let p = Projeto::novo();
    fs::remove_dir_all(p.raiz().join(".context")).unwrap();
    p.config(
        r#"{"catalogo": {"fontes": ["claude"], "com_stub": ["beta"]},
            "skill_para_especialista": {"beta": "especialista-y"}}"#,
    );
    escrever(
        &p.raiz().join(".claude/skills/beta/SKILL.md"),
        "---\nname: beta\ndescription: faz a coisa beta\n---\n",
    );
    escrever(
        &p.raiz().join(".claude/agents/especialista-y.md"),
        "---\nname: especialista-y\n---\n",
    );
    let (codigo, saida) = p.rodar(&["validar"]);
    assert_eq!(codigo, 0, "{saida}");
    let (codigo, saida) = p.rodar(&["stubs"]);
    assert_eq!(codigo, 0, "{saida}");
    let stub = fs::read_to_string(p.raiz().join(".claude/commands/beta.md")).unwrap();
    assert!(stub.contains("`.claude/skills/beta/SKILL.md`"), "{stub}");
}

#[test]
fn copia_fora_das_fontes_e_reprovada() {
    let p = Projeto::novo();
    p.config(r#"{"catalogo": {"descoberta": false, "fontes": ["dotcontext"]}}"#);
    escrever(&p.raiz().join(".claude/skills/alfa/SKILL.md"), "x");
    let (codigo, saida) = p.rodar(&["validar"]);
    assert_eq!(codigo, 1);
    assert!(saida.contains("cópia da biblioteca"), "{saida}");
}

#[test]
fn projeto_sem_regras_e_avisado() {
    let p = Projeto::novo();
    let (_, saida) = p.rodar(&["validar"]);
    assert!(saida.contains("aviso: regras do projeto vazias"), "{saida}");
    escrever(&p.raiz().join(".claude/roteador/regras.md"), "não faça X\n");
    let (_, saida) = p.rodar(&["validar"]);
    assert!(!saida.contains("regras do projeto vazias"), "{saida}");
}

#[test]
fn opcao_errada_nao_grava_nada() {
    let p = Projeto::novo();
    p.config(r#"{"catalogo": {"fontes": ["dotcontext"], "com_stub": ["alfa"]}}"#);
    let (codigo, _) = p.rodar(&["stubs", "--chek"]);
    assert_eq!(codigo, 2);
    assert!(!p.raiz().join(".claude/commands").exists());
    let (codigo, _) = p.rodar(&["validar", "--teto-payload=1"]);
    assert_eq!(codigo, 1, "a forma com `=` também vale");
}
