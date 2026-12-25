//! `hooks/roteador.sh`: entrega o evento ao binário e, sem um que rode, avisa sem quebrar a sessão.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use roteador_ferramentas::corpus::Temporario;
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn repositorio() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Roda o lançador com `raiz` como plugin; devolve (código, stdout).
fn lancar(raiz: &Path, evento: &str) -> (i32, String) {
    let mut filho = Command::new("sh")
        .arg(repositorio().join("hooks/roteador.sh"))
        .arg(evento)
        .env("CLAUDE_PLUGIN_ROOT", raiz)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // O lançador pode sair sem ler a entrada: o erro de escrita não importa.
    let _ = filho.stdin.take().unwrap().write_all(b"evento");
    let saida = filho.wait_with_output().unwrap();
    (
        saida.status.code().unwrap_or(-1),
        String::from_utf8(saida.stdout).unwrap(),
    )
}

fn binario(raiz: &Path, conteudo: &str) {
    fs::create_dir_all(raiz.join("bin")).unwrap();
    let arquivo = raiz.join("bin/roteador");
    fs::write(&arquivo, conteudo).unwrap();
    fs::set_permissions(&arquivo, fs::Permissions::from_mode(0o755)).unwrap();
}

fn conferir_aviso(raiz: &Path) {
    let (codigo, saida) = lancar(raiz, "SessionStart");
    assert_eq!(codigo, 0);
    let saida: Value = serde_json::from_str(&saida).unwrap();
    assert!(saida["systemMessage"].as_str().unwrap().contains("inativo"));
    // Nas demais mensagens, silêncio: o aviso não se repete.
    assert_eq!(lancar(raiz, "UserPromptSubmit"), (0, String::new()));
}

#[test]
fn sem_binario_avisa_so_no_inicio() {
    let temp = Temporario::novo("roteador-lancador-").unwrap();
    conferir_aviso(&temp.0);
}

#[test]
fn binario_de_outra_plataforma_vale_como_ausente() {
    let temp = Temporario::novo("roteador-lancador-").unwrap();
    binario(&temp.0, "\u{7f}ELF lixo");
    conferir_aviso(&temp.0);
}

#[test]
fn entrega_o_evento_e_repassa_o_codigo() {
    let temp = Temporario::novo("roteador-lancador-").unwrap();
    binario(
        &temp.0,
        "#!/bin/sh\n[ \"$1\" = versao ] && exit 0\n[ \"$1\" = hook ] && cat && exit 2\n",
    );
    assert_eq!(lancar(&temp.0, "FileChanged"), (2, "evento".into()));
}

/// Todo evento registrado no plugin passa pelo lançador e é tratado pelo motor.
#[test]
fn ganchos_registrados_usam_o_lancador() {
    let texto = fs::read_to_string(repositorio().join("hooks/hooks.json")).unwrap();
    let dados: Value = serde_json::from_str(&texto).unwrap();
    for (evento, grupos) in dados["hooks"].as_object().unwrap() {
        for grupo in grupos.as_array().unwrap() {
            for gancho in grupo["hooks"].as_array().unwrap() {
                assert_eq!(
                    gancho["command"].as_str().unwrap(),
                    format!("sh \"${{CLAUDE_PLUGIN_ROOT}}/hooks/roteador.sh\" {evento}")
                );
            }
        }
    }
}
