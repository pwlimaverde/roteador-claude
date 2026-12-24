//! Armazém em arquivos: trava do SO (`File::try_lock`, a mesma `flock` do Python no
//! Linux), gravação atômica (temporário + `rename`, modo 600) e log privado (append, 600),
//! no mesmo JSON de `adaptadores/armazem_arquivos.py`.

use roteador_nucleo::pyjson;
use serde_json::Value;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Trava exclusiva sobre um arquivo fixo; solta ao sair do escopo.
pub struct Trava {
    _arquivo: File,
}

fn opcoes_privadas() -> OpenOptions {
    let mut opcoes = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opcoes.mode(0o600);
    }
    opcoes
}

/// Trava exclusiva; erro `TimedOut` se não vier em `espera` (o `TimeoutError` do Python).
pub fn travar(caminho: &Path, espera: Duration) -> io::Result<Trava> {
    if let Some(pasta) = caminho.parent() {
        fs::create_dir_all(pasta)?;
    }
    let arquivo = opcoes_privadas()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(caminho)?;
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

/// JSON de objeto (o `ler_json` do Python: qualquer outra coisa vira `None`).
pub fn ler_json(caminho: &Path) -> Option<Value> {
    let texto = fs::read_to_string(caminho).ok()?;
    serde_json::from_str::<Value>(&texto)
        .ok()
        .filter(Value::is_object)
}

/// JSON com o recuo do Python (`json.dumps(..., ensure_ascii=False, indent=n)`).
pub fn texto_json(dado: &Value, recuo: usize) -> String {
    pyjson::recuado(dado, recuo)
}

/// Grava `conteudo` num temporário da mesma pasta e troca pelo destino (atômico).
pub fn gravar_atomico(caminho: &Path, temporario: &Path, conteudo: &[u8]) -> io::Result<()> {
    let resultado = (|| {
        let mut arquivo = opcoes_privadas()
            .write(true)
            .create(true)
            .truncate(true)
            .open(temporario)?;
        arquivo.write_all(conteudo)?;
        drop(arquivo);
        // Windows: um leitor com o destino aberto dá "acesso negado"; tenta de novo com
        // espera crescente, como o `armazem_arquivos.gravar_json` do Python.
        for tentativa in 0..20u64 {
            match fs::rename(temporario, caminho) {
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    sleep(Duration::from_millis(50 * (tentativa + 1)))
                }
                outro => return outro,
            }
        }
        fs::rename(temporario, caminho)
    })();
    if resultado.is_err() {
        let _ = fs::remove_file(temporario);
    }
    resultado
}

fn temporario_de(caminho: &Path) -> PathBuf {
    let pasta = caminho.parent().unwrap_or(Path::new("."));
    let nome = caminho
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("arquivo");
    pasta.join(format!(".{nome}.{}.tmp", std::process::id()))
}

/// Gravação atômica, modo 600, recuo `n` e `\n` no fim (o `armazem.gravar_json`).
pub fn gravar_json_recuo(caminho: &Path, dado: &Value, recuo: usize) -> io::Result<()> {
    let pasta = caminho.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(pasta)?;
    let mut texto = texto_json(dado, recuo);
    texto.push('\n');
    gravar_atomico(caminho, &temporario_de(caminho), texto.as_bytes())
}

/// `gravar_json` com o recuo padrão do Python (1).
pub fn gravar_json(caminho: &Path, dado: &Value) -> io::Result<()> {
    gravar_json_recuo(caminho, dado, 1)
}

/// Abre o log para acréscimo com modo 600 (cita pedidos e comandos do dono); um arquivo
/// antigo criado com 644 volta para 600.
pub fn abrir_log_privado(caminho: &Path) -> io::Result<File> {
    let arquivo = opcoes_privadas().append(true).create(true).open(caminho)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = arquivo.set_permissions(fs::Permissions::from_mode(0o600));
    }
    Ok(arquivo)
}

/// Acrescenta uma linha (já com `\n`) ao log privado.
pub fn acrescentar_linha(caminho: &Path, linha: &str) -> io::Result<()> {
    let mut arquivo = abrir_log_privado(caminho)?;
    arquivo.write_all(linha.as_bytes())
}

/// `acrescentar_jsonl`: gira para `<nome>.1` acima de `max_bytes`, sob a trava `<nome>.lock`;
/// sem a trava no prazo, escreve sem girar.
pub fn acrescentar_jsonl(caminho: &Path, linha: &Value, max_bytes: u64) -> io::Result<()> {
    let texto = format!("{}\n", pyjson::compacto(linha));
    let nome = caminho
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("log");
    let trava = caminho.with_file_name(format!("{nome}.lock"));
    match travar(&trava, Duration::from_secs(2)) {
        Ok(_t) => {
            if fs::metadata(caminho).is_ok_and(|m| m.len() > max_bytes) {
                fs::rename(caminho, caminho.with_file_name(format!("{nome}.1")))?;
            }
            acrescentar_linha(caminho, &texto)
        }
        Err(e) if e.kind() == io::ErrorKind::TimedOut => acrescentar_linha(caminho, &texto),
        Err(e) => Err(e),
    }
}

/// Nome da exceção que o Python levantaria para este erro de E/S (texto de status e log).
pub fn nome_do_erro(erro: &io::Error) -> &'static str {
    match erro.kind() {
        io::ErrorKind::NotFound => "FileNotFoundError",
        io::ErrorKind::PermissionDenied => "PermissionError",
        io::ErrorKind::TimedOut => "TimeoutError",
        io::ErrorKind::AlreadyExists => "FileExistsError",
        io::ErrorKind::IsADirectory => "IsADirectoryError",
        io::ErrorKind::NotADirectory => "NotADirectoryError",
        io::ErrorKind::InvalidData => "UnicodeDecodeError",
        _ => "OSError",
    }
}
