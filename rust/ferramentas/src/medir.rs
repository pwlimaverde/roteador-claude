//! Medição da partida do motor (M5.4): p50 e p95 de `politica`, `status-linha` e `hook`.
//!
//! Sem rede e sem classificador: a política recebe
//! respostas gravadas do corpus e o `hook` roda com o classificador `gravado`, num projeto
//! temporário montado como no corpus. A primeira execução de cada `hook` migra a configuração
//! e enche o cache do catálogo (como a primeira mensagem de uma sessão); as medidas são das
//! seguintes.

use crate::corpus::{self, Temporario, SID};
use serde_json::{json, Value};
use std::env;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

/// Variáveis do ambiente do usuário que o caso substitui (o resto do sistema fica).
const PREFIXOS_SUBSTITUIDOS: [&str; 3] = ["ROTEADOR_", "CLAUDE_", "TYPESAFE_"];

fn tempos_ms(
    comando: &Path,
    args: &[&str],
    entrada: &[u8],
    vezes: usize,
    ambiente: Option<(&[(String, String)], &Path)>,
) -> Result<Vec<f64>, String> {
    let mut tempos = Vec::with_capacity(vezes);
    for _ in 0..vezes {
        let mut cmd = Command::new(comando);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match ambiente {
            Some((env_caso, pasta)) => {
                for (k, _) in env::vars() {
                    if !PREFIXOS_SUBSTITUIDOS.iter().any(|p| k.starts_with(p)) {
                        continue;
                    }
                    cmd.env_remove(k);
                }
                cmd.envs(env_caso.iter().map(|(k, v)| (k.as_str(), v.as_str())))
                    .current_dir(pasta);
            }
            None => {
                cmd.env_clear()
                    .env("PATH", env::var("PATH").unwrap_or_default())
                    .env("LANG", "C.UTF-8");
            }
        }
        // O binário de release procuraria versão nova no início da sessão.
        cmd.env("ROTEADOR_ATUALIZACAO", "desligada");
        let inicio = Instant::now();
        let mut filho = cmd
            .spawn()
            .map_err(|e| format!("{}: {e}", comando.display()))?;
        if let Some(mut stdin) = filho.stdin.take() {
            use std::io::Write;
            let _ = stdin.write_all(entrada);
        }
        let saida = filho.wait().map_err(|e| e.to_string())?;
        if !saida.success() {
            return Err(format!("{} {:?} saiu com {saida}", comando.display(), args));
        }
        tempos.push(inicio.elapsed().as_secs_f64() * 1000.0);
    }
    Ok(tempos)
}

/// `p50 X ms · p95 Y ms`, com a mesma conta do script antigo (mediana; p95 pelo índice `n*0.95-1`).
fn resumir(mut tempos: Vec<f64>) -> String {
    tempos.sort_by(|a, b| a.total_cmp(b));
    let n = tempos.len();
    if n == 0 {
        return "sem medidas".into();
    }
    let meio = n / 2;
    let p50 = if n % 2 == 1 {
        tempos[meio]
    } else {
        (tempos[meio - 1] + tempos[meio]) / 2.0
    };
    let indice = (n as f64 * 0.95) as usize;
    let p95 = tempos[indice.saturating_sub(1).min(n - 1)];
    format!("p50 {p50:.1} ms · p95 {p95:.1} ms")
}

fn caso_por(casos: &[Value], predicado: impl Fn(&Value) -> bool) -> Result<&Value, String> {
    casos
        .iter()
        .find(|c| predicado(c))
        .ok_or_else(|| "caso do corpus não encontrado".into())
}

/// Imprime as medidas do binário `motor`.
pub fn comando(motor: &Path, vezes: usize) -> Result<(), String> {
    let casos = corpus::carregar_casos()?;
    let politica = caso_por(&casos, |c| c["tipo"] == "politica")?;
    let mut config = serde_json::from_str::<Value>(
        &std::fs::read_to_string(corpus::raiz().join("config/roteador.config.json"))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if config.is_null() {
        config = json!({});
    }
    let entrada_politica = serde_json::to_vec(&json!({
        "config": config,
        "respostas": politica["respostas"],
        "texto": politica["texto"],
    }))
    .map_err(|e| e.to_string())?;

    // Ganchos: uma mensagem que passa pela decisão inteira e um `Stop`, que só toca a continuidade.
    let gancho_tarefa = caso_por(&casos, |c| c["nome"] == "gancho-tarefa-nova")?;
    let gancho_stop = caso_por(&casos, |c| {
        c["tipo"] == "gancho" && c["evento"]["hook_event_name"] == "Stop"
    })?;
    let ganchos = [
        ("hook UserPromptSubmit", gancho_tarefa),
        ("hook Stop", gancho_stop),
    ];

    println!(
        "rust   politica     {}",
        resumir(tempos_ms(
            motor,
            &["politica"],
            &entrada_politica,
            vezes,
            None
        )?)
    );
    println!(
        "rust   status-linha {}",
        resumir(tempos_ms(motor, &["status-linha"], b"{}", vezes, None)?)
    );
    for (rotulo, caso) in ganchos {
        let temp = Temporario::novo("roteador-partida-").map_err(|e| e.to_string())?;
        let ambiente = corpus::montar_projeto(&temp.0, caso)?;
        let projeto = temp.0.join("projeto");
        let mut evento = serde_json::Map::new();
        evento.insert("session_id".into(), json!(SID));
        evento.insert("cwd".into(), json!(projeto.display().to_string()));
        if let Some(sobre) = caso["evento"].as_object() {
            for (k, v) in sobre {
                evento.insert(k.clone(), v.clone());
            }
        }
        let bruto = serde_json::to_vec(&Value::Object(evento)).map_err(|e| e.to_string())?;
        // Primeira execução (migração e cache): fora da medida.
        tempos_ms(motor, &["hook"], &bruto, 1, Some((&ambiente, &projeto)))?;
        let medidas = tempos_ms(motor, &["hook"], &bruto, vezes, Some((&ambiente, &projeto)))?;
        println!("rust   {rotulo:<21} {}", resumir(medidas));
    }
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::resumir;

    #[test]
    fn mediana_e_p95_como_o_script_antigo() {
        // 1..=10: mediana 5.5; p95 = tempos[int(10*0.95)-1] = tempos[8] = 9.
        let medidas: Vec<f64> = (1..=10).map(f64::from).collect();
        assert_eq!(resumir(medidas), "p50 5.5 ms · p95 9.0 ms");
    }
}
