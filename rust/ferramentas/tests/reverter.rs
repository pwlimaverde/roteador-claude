//! `troca --reverter` e `--status` com arquivos temporários, sem falar com o systemd.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use roteador_ferramentas::corpus::Temporario;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use std::process::Command;

const UNIT_ANTIGA: &str = "[Service]\nExecStart=/usr/bin/antigo --verificar\n";
const DROPIN: &str = "[Service]\nExecStart=\nExecStart=/opt/plugin/bin/roteador verificar\n";

fn sha(texto: &str) -> String {
    Sha256::digest(texto.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn troca(base: &Path, args: &[&str]) -> (bool, String) {
    let saida = Command::new(env!("CARGO_BIN_EXE_roteador-ferramentas"))
        .arg("troca")
        .args(args)
        .args(["--sem-recarregar", "--projeto"])
        .arg(base.join("projeto"))
        .arg("--unit")
        .arg(base.join("x.service"))
        .env("HOME", base)
        .env("CLAUDE_CONFIG_DIR", base.join("claude"))
        .output()
        .unwrap();
    let texto = String::from_utf8_lossy(&saida.stdout).into_owned()
        + &String::from_utf8_lossy(&saida.stderr);
    (saida.status.success(), texto)
}

#[test]
fn reverter_restaura_a_unit_e_desativa_o_dropin() {
    let temp = Temporario::novo("roteador-reverter-").unwrap();
    let base = temp.0.canonicalize().unwrap();
    let unit = base.join("x.service");
    let unit_trocada = "[Service]\nExecStart=/outro\n";
    fs::write(&unit, unit_trocada).unwrap();
    let dropins = base.join("x.service.d");
    fs::create_dir_all(&dropins).unwrap();
    fs::write(dropins.join("10-motor-rust.conf"), DROPIN).unwrap();
    // Drop-in de outra coisa: fica.
    fs::write(dropins.join("20-limite.conf"), "[Service]\nNice=5\n").unwrap();
    let backup = base.join("backup");
    fs::create_dir_all(&backup).unwrap();
    fs::write(backup.join("0-x.service"), UNIT_ANTIGA).unwrap();
    fs::write(
        backup.join("manifesto.json"),
        json!({"arquivos": [{"original": unit, "copia": "0-x.service", "existia": true,
            "modo": "0o644", "sha256": sha(UNIT_ANTIGA), "sha256_depois": sha(unit_trocada)}]})
        .to_string(),
    )
    .unwrap();

    let (_, saida) = troca(&base, &["--status"]);
    assert!(
        saida.contains("ExecStart=/opt/plugin/bin/roteador verificar"),
        "{saida}"
    );
    let (ok, saida) = troca(&base, &["--reverter", backup.to_str().unwrap()]);
    assert!(ok, "{saida}");
    assert_eq!(fs::read_to_string(&unit).unwrap(), UNIT_ANTIGA);
    assert!(!dropins.join("10-motor-rust.conf").exists());
    assert_eq!(
        fs::read_to_string(dropins.join("10-motor-rust.conf.desativado")).unwrap(),
        DROPIN
    );
    assert!(dropins.join("20-limite.conf").exists());
    let (_, saida) = troca(&base, &["--status"]);
    assert!(saida.contains("ExecStart=/usr/bin/antigo"), "{saida}");
}

#[test]
fn copia_adulterada_nao_restaura_nada() {
    let temp = Temporario::novo("roteador-reverter-").unwrap();
    let base = temp.0.canonicalize().unwrap();
    let unit = base.join("x.service");
    fs::write(&unit, "atual").unwrap();
    let backup = base.join("backup");
    fs::create_dir_all(&backup).unwrap();
    fs::write(backup.join("0-x.service"), "adulterado").unwrap();
    fs::write(
        backup.join("manifesto.json"),
        json!({"arquivos": [{"original": unit, "copia": "0-x.service", "existia": true,
            "modo": "0o644", "sha256": sha(UNIT_ANTIGA), "sha256_depois": sha("atual")}]})
        .to_string(),
    )
    .unwrap();
    let (ok, _) = troca(&base, &["--reverter", backup.to_str().unwrap()]);
    assert!(!ok);
    assert_eq!(fs::read_to_string(&unit).unwrap(), "atual");
}
