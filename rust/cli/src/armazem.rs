//! Armazém em arquivos: trava do SO (`File::try_lock`, a mesma `flock` do Python no
//! Linux) e gravação atômica (temporário + `rename`, modo 600), no mesmo JSON.

use serde_json::Value;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Trava exclusiva sobre um arquivo fixo; solta ao sair do escopo.
pub struct Trava {
    _arquivo: File,
}

pub fn travar(caminho: &Path, espera: Duration) -> io::Result<Trava> {
    if let Some(pasta) = caminho.parent() {
        fs::create_dir_all(pasta)?;
    }
    let mut opcoes = OpenOptions::new();
    opcoes.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opcoes.mode(0o600);
    }
    let arquivo = opcoes.open(caminho)?;
    let limite = Instant::now() + espera;
    loop {
        match arquivo.try_lock() {
            Ok(()) => return Ok(Trava { _arquivo: arquivo }),
            Err(TryLockError::WouldBlock) if Instant::now() < limite => {
                sleep(Duration::from_millis(20))
            }
            Err(TryLockError::WouldBlock) => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    caminho.display().to_string(),
                ))
            }
            Err(TryLockError::Error(e)) => return Err(e),
        }
    }
}

pub fn ler_json(caminho: &Path) -> Option<Value> {
    let texto = fs::read_to_string(caminho).ok()?;
    serde_json::from_str::<Value>(&texto)
        .ok()
        .filter(Value::is_object)
}

/// JSON com o recuo do Python (`json.dumps(..., ensure_ascii=False, indent=n)`).
pub fn texto_json(dado: &Value, recuo: usize) -> String {
    let espacos = vec![b' '; recuo];
    let formatador = serde_json::ser::PrettyFormatter::with_indent(&espacos);
    let mut saida = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(&mut saida, formatador);
    if serde::Serialize::serialize(dado, &mut ser).is_err() {
        return String::from("null");
    }
    String::from_utf8(saida).unwrap_or_default()
}

/// Gravação atômica, modo 600, com `\n` no fim (como o `armazem.gravar_json`).
pub fn gravar_json(caminho: &Path, dado: &Value) -> io::Result<()> {
    let pasta = caminho.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(pasta)?;
    let nome = caminho
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("arquivo");
    let temporario = pasta.join(format!(".{nome}.{}.tmp", std::process::id()));
    let resultado = (|| {
        let mut opcoes = OpenOptions::new();
        opcoes.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opcoes.mode(0o600);
        }
        let mut arquivo = opcoes.open(&temporario)?;
        arquivo.write_all(texto_json(dado, 1).as_bytes())?;
        arquivo.write_all(b"\n")?;
        arquivo.sync_all()?;
        drop(arquivo);
        // Windows: um leitor com o destino aberto dá "acesso negado"; tenta de novo com
        // espera crescente, como o `armazem_arquivos.gravar_json` do Python.
        for tentativa in 0..20u64 {
            match fs::rename(&temporario, caminho) {
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    sleep(Duration::from_millis(50 * (tentativa + 1)))
                }
                outro => return outro,
            }
        }
        fs::rename(&temporario, caminho)
    })();
    if resultado.is_err() {
        let _ = fs::remove_file(&temporario);
    }
    resultado
}
