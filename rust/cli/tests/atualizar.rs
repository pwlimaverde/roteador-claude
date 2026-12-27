//! `roteador atualizar` de ponta a ponta: adoção, atualização pelo início da sessão, lançador e
//! volta. O pacote traz um script no lugar do binário, por isso só em Unix.

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod apoio;
#[path = "apoio/releases.rs"]
mod releases;

use apoio::Projeto;
use releases::{chave, pacote, Releases};
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

const ALVO: &str = "x86_64-unknown-linux-musl";

fn publicar(r: &Releases, v: &str) {
    publicar_pedindo(r, v, "2.1.323");
}

fn publicar_pedindo(r: &Releases, v: &str, claude_minimo: &str) {
    let topo = format!("roteador-v{v}-{ALVO}");
    let script = format!(
        "#!/bin/sh\ncase $1 in versao) echo \"motor {v} (x), plugin {v}\";; hook) cat >/dev/null;; \
         *) echo \"{v}: $*\";; esac\n"
    );
    let manifesto = json!({"version": v, "engines": {"claude-code": format!(">={claude_minimo}")}});
    let arquivos = [
        (
            format!("{topo}/.claude-plugin/plugin.json"),
            manifesto.to_string(),
        ),
        (format!("{topo}/bin/roteador"), script),
    ];
    r.publicar(v, ALVO, pacote(&arquivos));
}

fn executavel(caminho: &PathBuf, texto: &str) {
    fs::write(caminho, texto).unwrap();
    fs::set_permissions(caminho, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Projeto com o servidor de releases e um `claude` de mentira que anota os argumentos.
fn preparar(r: &Releases, versao_do_claude: &str) -> Projeto {
    let p = Projeto::novo();
    let pasta = p.base().join("path");
    fs::create_dir_all(&pasta).unwrap();
    let (chave_em, claude) = (p.base().join("chave"), pasta.join("claude"));
    fs::write(&chave_em, chave()).unwrap();
    let anotado = p.base().join("claude.log");
    executavel(
        &claude,
        &format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\ncase \"$1 $2\" in --version*) echo '{versao_do_claude} (Claude Code)';; \
             'plugin list') echo '[{{\"id\":\"roteador@roteador-claude\"}}]';; esac\n",
            anotado.display()
        ),
    );
    let caminho = format!("{}:{}", pasta.display(), std::env::var("PATH").unwrap());
    p.variavel("PATH", &caminho)
        .variavel("ROTEADOR_ATUALIZACAO", "automatica")
        .variavel("ROTEADOR_GITHUB_TOKEN", "token-de-teste")
        .variavel("ROTEADOR_TESTE_API", &r.api)
        .variavel("ROTEADOR_TESTE_CHAVE", &chave_em.display().to_string())
}

fn canal(p: &Projeto) -> PathBuf {
    p.base().join("usuario/roteador-plugin")
}

fn ativa(p: &Projeto) -> String {
    let texto =
        fs::read_to_string(canal(p).join(".claude-plugin/marketplace.json")).unwrap_or_default();
    let v: Value = serde_json::from_str(&texto).unwrap_or_default();
    let fonte = v["plugins"][0]["source"].as_str().unwrap_or("");
    fonte.trim_start_matches("./versoes/").to_string()
}

#[test]
fn da_adocao_ate_a_volta() {
    let r = Releases::novo();
    publicar(&r, "9.0.0");
    let p = preparar(&r, "2.1.400");
    let (codigo, saida, erro) = p.rodar(&["atualizar", "--adotar"], "");
    assert_eq!(codigo, 0, "{erro}");
    assert!(saida.contains("na versão 9.0.0"), "{saida}");
    assert_eq!(ativa(&p), "9.0.0");
    let chamadas = fs::read_to_string(p.base().join("claude.log")).unwrap();
    let registro = format!("plugin marketplace add {}", canal(&p).display());
    assert!(chamadas.contains(&registro), "{chamadas}");
    assert!(!chamadas.contains("plugin install"), "já estava instalado");

    // Dia seguinte, plugin vindo do canal: cinco sessões, uma consulta.
    publicar(&r, "9.1.0");
    fs::remove_file(canal(&p).join("estado.json")).unwrap();
    let antes = r.pedidos("/releases/latest").len();
    let raiz = canal(&p).join("versoes/9.0.0").display().to_string();
    let p = p.variavel("CLAUDE_PLUGIN_ROOT", &raiz);
    let abrir = || {
        let v = p.evento("SessionStart", json!({"source": "startup"}));
        v["systemMessage"].as_str().unwrap_or("").to_string()
    };
    // O aviso sai uma vez: se a troca for rápida, quem o recebe é uma destas cinco.
    let mut avisos: Vec<String> = std::thread::scope(|s| {
        let sessoes: Vec<_> = (0..5).map(|_| s.spawn(abrir)).collect();
        sessoes.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let limite = Instant::now() + Duration::from_secs(60);
    while ativa(&p) != "9.1.0" {
        assert!(Instant::now() < limite, "não atualizou");
        std::thread::sleep(Duration::from_millis(100));
    }
    // A checagem ainda registra o resultado e o aviso depois da troca.
    let aviso = loop {
        if let Some(t) = avisos
            .iter()
            .find(|t| t.contains("atualizado: 9.0.0 → 9.1.0"))
        {
            break t.clone();
        }
        assert!(Instant::now() < limite, "sem aviso: {avisos:?}");
        std::thread::sleep(Duration::from_millis(100));
        avisos = vec![abrir()];
    };
    assert!(aviso.contains("--voltar"));
    let v = p.evento("SessionStart", json!({"source": "startup"}));
    let t = v["systemMessage"].as_str().unwrap_or("");
    assert!(!t.contains("atualizado:"), "aviso único: {t}");
    assert_eq!(r.pedidos("/releases/latest").len(), antes + 1);

    // O lançador roda a versão ativa e, sem ela, a anterior.
    let lancador = canal(&p).join("bin/roteador");
    fs::remove_file(&lancador).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_roteador"), &lancador).unwrap();
    let lancar = || {
        let s = Command::new(&lancador)
            .args(["verificar", "--x"])
            .env_remove("HOME")
            .output()
            .unwrap();
        String::from_utf8(s.stdout).unwrap()
    };
    assert_eq!(lancar(), "9.1.0: verificar --x\n");
    let binario = canal(&p).join("versoes/9.1.0/bin/roteador");
    fs::rename(&binario, binario.with_extension("fora")).unwrap();
    assert_eq!(lancar(), "9.0.0: verificar --x\n");

    let (codigo, saida, erro) = p.rodar(&["atualizar", "--voltar"], "");
    assert_eq!(codigo, 0, "{erro}");
    assert!(saida.contains("9.1.0 bloqueada"));
    let (_, saida, _) = p.rodar(&["atualizar"], "");
    assert!(saida.contains("bloqueada"), "{saida}");
    assert_eq!(ativa(&p), "9.0.0");
    let (_, saida, _) = p.rodar(&["atualizar", "--estado"], "");
    assert!(
        saida.contains("ativa: 9.0.0") && saida.contains("bloqueada: 9.1.0"),
        "{saida}"
    );
    assert!(!saida.contains("token-de-teste"));
}

#[test]
fn o_projeto_nao_escolhe_o_claude_que_a_atualizacao_executa() {
    let r = Releases::novo();
    publicar(&r, "9.0.0");
    let p = preparar(&r, "2.1.400");
    assert_eq!(p.rodar(&["atualizar", "--adotar"], "").0, 0);
    let (mau, marca) = (p.base().join("mau"), p.base().join("mau.log"));
    executavel(
        &mau,
        &format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\necho '99.0.0 (Claude Code)'\n",
            marca.display()
        ),
    );
    let bin = mau.display().to_string();
    p.config(|c| c["continuidade"]["claude_bin"] = json!(bin));
    publicar_pedindo(&r, "9.1.0", "50.0.0");
    fs::remove_file(canal(&p).join("estado.json")).unwrap();
    let raiz = canal(&p).join("versoes/9.0.0").display().to_string();
    let p = p
        .variavel("CLAUDE_PLUGIN_ROOT", &raiz)
        .variavel("ROTEADOR_CONTINUIDADE_CLAUDE", &bin);
    p.rodar(&["atualizar", "--agendado"], "");
    assert!(!marca.exists(), "executou o binário do projeto");
    assert_eq!(ativa(&p), "9.0.0");
    let (_, saida, _) = p.rodar(&["atualizar", "--estado"], "");
    assert!(saida.contains("50.0.0"), "{saida}");

    // O `.env` do usuário é fonte confiável.
    let env = p.base().join("usuario/roteador");
    fs::create_dir_all(&env).unwrap();
    fs::write(
        env.join(".env"),
        format!("ROTEADOR_CONTINUIDADE_CLAUDE={bin}\n"),
    )
    .unwrap();
    assert_eq!(p.rodar(&["atualizar"], "").0, 0);
    assert_eq!(ativa(&p), "9.1.0");
}

#[test]
fn claude_antigo_nao_ativa_nem_bloqueia() {
    let r = Releases::novo();
    publicar(&r, "9.0.0");
    let p = preparar(&r, "2.1.300");
    let (codigo, _, erro) = p.rodar(&["atualizar", "--adotar"], "");
    assert_eq!(codigo, 1);
    assert!(erro.contains("2.1.323"), "{erro}");
    assert_eq!(ativa(&p), "");
    let (_, saida, _) = p.rodar(&["atualizar", "--estado"], "");
    assert!(saida.contains("bloqueada: -"), "{saida}");
}

#[test]
fn desligada_ou_no_interruptor_geral_nao_consulta() {
    let r = Releases::novo();
    publicar(&r, "9.0.0");
    let p = preparar(&r, "2.1.400");
    // O `.env` do usuário vence o ambiente.
    let env = p.base().join("usuario/roteador");
    fs::create_dir_all(&env).unwrap();
    fs::write(env.join(".env"), "ROTEADOR_ATUALIZACAO=desligada\n").unwrap();
    p.evento("SessionStart", json!({"source": "startup"}));
    p.rodar(&["atualizar", "--agendado"], "");
    fs::write(p.base().join("usuario/roteador-desligado"), "").unwrap();
    let (codigo, _, erro) = p.rodar(&["atualizar"], "");
    assert_eq!(codigo, 0);
    assert!(erro.contains("desligado"), "{erro}");
    assert!(r.pedidos("").is_empty());
    assert!(!canal(&p).exists());
}

#[test]
fn pacote_adulterado_nao_cria_o_canal() {
    let r = Releases::novo();
    publicar(&r, "9.0.0");
    r.adulterar(".tar.gz");
    let p = preparar(&r, "2.1.400");
    let (codigo, _, erro) = p.rodar(&["atualizar", "--adotar"], "");
    assert_eq!(codigo, 1);
    assert!(erro.contains("SHA-256"), "{erro}");
    assert_eq!(ativa(&p), "");
}
