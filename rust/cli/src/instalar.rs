//! `roteador instalar`: prepara um projeto e, se pedido, o agendador da máquina.
//!
//! Grava `.claude/roteador/{config.json,regras.md,.gitignore}` no projeto e, para o agendador,
//! unit + timer do systemd, linha de crontab ou XML do Agendador de Tarefas, sempre com o
//! próprio binário (`<binário> verificar`).
//!
//! Sem `--aplicar`, só grava os arquivos e mostra os comandos de ativação; com `--aplicar`,
//! executa-os. Os testes nunca usam `--aplicar`.

use crate::atualizar::Canal;
use crate::caminhos;
use roteador_nucleo::formato;
use roteador_nucleo::json::objeto_mut;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const NOME: &str = "roteador-continuidade";
const MARCA_CRON: &str = "# roteador-continuidade";
const TAREFA_SCHTASKS: &str = "\\Roteador\\Continuidade";

const GITIGNORE_ESTADO: &str =
    "# Estado de máquina do roteador: só a configuração e as regras vão para o git.\n\
     *\n!.gitignore\n!config.json\n!regras.md\n";
const PASSOS_PLUGIN: [&str; 2] = [
    "claude plugin marketplace add <repositório do roteador>",
    "claude plugin install roteador@roteador-claude --scope project",
];

const USO: &str = "usage: roteador instalar [-h] [--projeto PROJETO] [--forcar]
                         [--agendador {systemd,cron,schtasks}]
                         [--remover-agendador {systemd,cron,schtasks}]
                         [--usuario] [--destino-agendador DESTINO_AGENDADOR]
                         [--intervalo-min INTERVALO_MIN] [--aplicar]";

const AJUDA: &str = "
`roteador instalar`: prepara um projeto e, se pedido, o agendador da máquina (plano 49, 5.2).

options:
  -h, --help            show this help message and exit
  --projeto PROJETO
  --forcar              sobrescreve config.json, regras.md e .gitignore
  --agendador {systemd,cron,schtasks}
  --remover-agendador {systemd,cron,schtasks}
  --usuario             systemd: unit do usuário (systemctl --user)
  --destino-agendador DESTINO_AGENDADOR
  --intervalo-min INTERVALO_MIN
  --aplicar             executa os comandos de ativação/remoção";

/// Erro de argumento (sai com 2).
fn erro_uso(texto: &str) -> i32 {
    eprintln!("{USO}\nroteador instalar: error: {texto}");
    2
}

// ------------------------------------------------------------ texto
/// Argumento seguro para um shell POSIX: aspas simples só quando preciso.
pub fn aspas_shell(s: &str) -> String {
    if s.is_empty() {
        return "''".into();
    }
    let seguro = s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "@%+=:,./-_".contains(c));
    if seguro {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\"'\"'"))
    }
}

/// Escapa texto para XML.
fn escapar_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// `read_text`: novas linhas universais (`\r\n` e `\r` viram `\n`).
fn ler_texto(caminho: &Path) -> std::io::Result<String> {
    Ok(std::fs::read_to_string(caminho)?
        .replace("\r\n", "\n")
        .replace('\r', "\n"))
}

/// No Windows, `\n` vira `\r\n`.
fn com_fim_de_linha(texto: &str) -> String {
    if cfg!(windows) {
        texto.replace('\n', "\r\n")
    } else {
        texto.to_string()
    }
}

/// Caminho como texto (sem o prefixo `\\?\` do Windows).
fn exibir(caminho: &Path) -> String {
    let texto = caminho.to_string_lossy();
    texto
        .strip_prefix(r"\\?\")
        .map(str::to_string)
        .unwrap_or_else(|| texto.into_owned())
}

fn resolver(caminho: &Path) -> PathBuf {
    caminho
        .canonicalize()
        .map(|p| PathBuf::from(exibir(&p)))
        .or_else(|_| std::path::absolute(caminho))
        .unwrap_or_else(|_| caminho.to_path_buf())
}

fn pasta_pessoal() -> PathBuf {
    let ordem = if cfg!(windows) {
        ["USERPROFILE", "HOME"]
    } else {
        ["HOME", "USERPROFILE"]
    };
    ordem
        .iter()
        .find_map(|n| std::env::var_os(n).filter(|v| !v.is_empty()))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

// ------------------------------------------------------------ agendadores
#[derive(Clone, Copy, PartialEq, Eq)]
enum Agendador {
    Systemd { usuario: bool },
    Cron,
    Schtasks,
}

impl Agendador {
    fn de_nome(nome: &str, usuario: bool) -> Option<Self> {
        match nome {
            "systemd" => Some(Agendador::Systemd { usuario }),
            "cron" => Some(Agendador::Cron),
            "schtasks" => Some(Agendador::Schtasks),
            _ => None,
        }
    }

    fn destino_padrao(self) -> PathBuf {
        match self {
            Agendador::Systemd { usuario: true } => {
                pasta_pessoal().join(".config").join("systemd").join("user")
            }
            Agendador::Systemd { usuario: false } => PathBuf::from("/etc/systemd/system"),
            Agendador::Cron | Agendador::Schtasks => pasta_pessoal()
                .join(".claude")
                .join("roteador-continuidade")
                .join("agendador"),
        }
    }

    /// Arquivos gerados (nome, texto), com os caminhos já resolvidos.
    fn arquivos(
        self,
        executavel: &[String],
        ambiente: &[(String, String)],
        intervalo_min: i64,
    ) -> Vec<(String, String)> {
        let mut ambiente = ambiente.to_vec();
        ambiente.sort();
        match self {
            Agendador::Systemd { .. } => {
                let envs = ambiente
                    .iter()
                    .map(|(k, v)| {
                        format!(
                            "Environment=\"{k}={}\"",
                            v.replace('\\', "\\\\").replace('"', "\\\"")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let comando = executavel
                    .iter()
                    .map(|p| aspas_shell(p))
                    .collect::<Vec<_>>()
                    .join(" ");
                let service = format!(
                    "# Gerado por `roteador instalar --agendador systemd`; não edite à mão.
# Verificador da continuidade após limite de uso do Claude Code.
[Unit]
Description=Roteador: verificador da continuidade apos limite de uso
After=network-online.target
Wants=network-online.target

[Service]
Type=oneshot
{envs}
ExecStart={comando}
# O trabalhador destacado de cada retomada precisa sobreviver ao fim do oneshot.
KillMode=process
TimeoutStartSec=5h
Nice=5
# Sob pressão de memória, o kernel mata a retomada antes de qualquer serviço do sistema.
OOMScoreAdjust=900
"
                );
                let timer = format!(
                    "# Gerado por `roteador instalar --agendador systemd`; não edite à mão.
[Unit]
Description=Roteador: agenda o verificador da continuidade

[Timer]
OnBootSec=3min
OnCalendar=*:0/{intervalo_min}
Persistent=true
AccuracySec=30s

[Install]
WantedBy=timers.target
"
                );
                vec![
                    (format!("{NOME}.service"), service),
                    (format!("{NOME}.timer"), timer),
                ]
            }
            Agendador::Cron => {
                let envs = ambiente
                    .iter()
                    .map(|(k, v)| format!("{k}={}", aspas_shell(v)))
                    .collect::<Vec<_>>()
                    .join(" ");
                let comando = executavel
                    .iter()
                    .map(|p| aspas_shell(p))
                    .collect::<Vec<_>>()
                    .join(" ");
                vec![(
                    format!("{NOME}.cron"),
                    format!(
                        "*/{intervalo_min} * * * * {envs} {comando} >/dev/null 2>&1 {MARCA_CRON}\n"
                    ),
                )]
            }
            Agendador::Schtasks => {
                // O Agendador não tem variáveis por tarefa: o comando passa por `cmd /c set ... &&`.
                let sets = ambiente
                    .iter()
                    .map(|(k, v)| format!("set \"{k}={v}\""))
                    .collect::<Vec<_>>()
                    .join(" && ");
                let programa = executavel
                    .iter()
                    .map(|p| {
                        if p.contains(' ') {
                            format!("\"{p}\"")
                        } else {
                            p.clone()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let argumentos = escapar_xml(&if sets.is_empty() {
                    format!("/c {programa}")
                } else {
                    format!("/c {sets} && {programa}")
                });
                let xml = format!(
                    r#"<?xml version="1.0" encoding="UTF-16"?>
<!-- Gerado por `roteador instalar --agendador schtasks`; não edite à mão. -->
<Task version="1.4" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Roteador: verificador da continuidade</Description></RegistrationInfo>
  <Triggers>
    <TimeTrigger>
      <Repetition><Interval>PT{intervalo_min}M</Interval><StopAtDurationEnd>false</StopAtDurationEnd></Repetition>
      <StartBoundary>2026-01-01T00:00:00</StartBoundary>
      <Enabled>true</Enabled>
    </TimeTrigger>
  </Triggers>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <ExecutionTimeLimit>PT5H</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec><Command>cmd.exe</Command><Arguments>{argumentos}</Arguments></Exec>
  </Actions>
</Task>
"#
                );
                vec![(format!("{NOME}.xml"), xml)]
            }
        }
    }

    fn systemctl(usuario: bool) -> Vec<String> {
        if usuario {
            vec!["systemctl".into(), "--user".into()]
        } else {
            vec!["systemctl".into()]
        }
    }

    fn comandos_ativar(self, destino: &Path) -> Vec<Vec<String>> {
        match self {
            Agendador::Systemd { usuario } => {
                let base = Self::systemctl(usuario);
                vec![
                    [base.clone(), vec!["daemon-reload".into()]].concat(),
                    [
                        base,
                        vec!["enable".into(), "--now".into(), format!("{NOME}.timer")],
                    ]
                    .concat(),
                ]
            }
            Agendador::Cron => {
                let arquivo = aspas_shell(&exibir(&destino.join(format!("{NOME}.cron"))));
                vec![vec![
                    "sh".into(),
                    "-c".into(),
                    format!(
                        "(crontab -l 2>/dev/null | grep -v '{MARCA_CRON}'; cat {arquivo}) | crontab -"
                    ),
                ]]
            }
            Agendador::Schtasks => vec![vec![
                "schtasks".into(),
                "/Create".into(),
                "/TN".into(),
                TAREFA_SCHTASKS.into(),
                "/XML".into(),
                exibir(&destino.join(format!("{NOME}.xml"))),
                "/F".into(),
            ]],
        }
    }

    fn comandos_remover(self) -> Vec<Vec<String>> {
        match self {
            Agendador::Systemd { usuario } => {
                let base = Self::systemctl(usuario);
                vec![
                    [
                        base.clone(),
                        vec!["disable".into(), "--now".into(), format!("{NOME}.timer")],
                    ]
                    .concat(),
                    [base, vec!["daemon-reload".into()]].concat(),
                ]
            }
            Agendador::Cron => vec![vec![
                "sh".into(),
                "-c".into(),
                format!("crontab -l 2>/dev/null | grep -v '{MARCA_CRON}' | crontab -"),
            ]],
            Agendador::Schtasks => vec![vec![
                "schtasks".into(),
                "/Delete".into(),
                "/TN".into(),
                TAREFA_SCHTASKS.into(),
                "/F".into(),
            ]],
        }
    }
}

// ------------------------------------------------------------ gravação
/// Grava um arquivo gerado. Falha de escrita interrompe o comando: nada de relatar sucesso nem rodar os comandos de ativação depois dela.
fn gravar(
    caminho: &Path,
    texto: &str,
    forcar: bool,
    relatorio: &mut Vec<String>,
    utf16: bool,
) -> Result<(), String> {
    if caminho.exists() && !forcar {
        relatorio.push(format!("mantido  {}", exibir(caminho)));
        return Ok(());
    }
    let texto = com_fim_de_linha(texto);
    let bytes: Vec<u8> = if utf16 {
        // UTF-16 com BOM, little-endian (o que o `schtasks` espera).
        let mut b = vec![0xFF, 0xFE];
        for u in texto.encode_utf16() {
            b.extend_from_slice(&u.to_le_bytes());
        }
        b
    } else {
        texto.into_bytes()
    };
    let resultado = caminho
        .parent()
        .map(std::fs::create_dir_all)
        .unwrap_or(Ok(()))
        .and_then(|()| std::fs::write(caminho, bytes));
    resultado.map_err(|e| format!("falha ao gravar {}: {e}", exibir(caminho)))?;
    relatorio.push(format!("gravado  {}", exibir(caminho)));
    Ok(())
}

fn detectar_catalogo(projeto: &Path) -> Vec<&'static str> {
    if projeto.join(".context").join("skills").is_dir() {
        vec!["dotcontext", "claude"]
    } else {
        vec!["claude"]
    }
}

fn modelos() -> Result<PathBuf, String> {
    caminhos::raiz_plugin()
        .map(|r| r.join("modelos"))
        .filter(|m| m.is_dir())
        .ok_or_else(|| {
            "pasta `modelos/` do plugin não encontrada (o binário fica em `<plugin>/bin/`)".into()
        })
}

fn instalar_projeto(projeto: &Path, forcar: bool) -> Result<Vec<String>, String> {
    let dir_modelos = modelos()?;
    let mut config: Value = serde_json::from_str(
        &ler_texto(&dir_modelos.join("config.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let fontes = detectar_catalogo(projeto);
    let mapa = config
        .as_object_mut()
        .ok_or("modelos/config.json não é um objeto")?;
    objeto_mut(mapa, "catalogo").insert("fontes".into(), json!(fontes));
    if fontes.contains(&"dotcontext") && projeto.join(".context").join("workflow").is_dir() {
        let extensoes = objeto_mut(mapa, "extensoes");
        objeto_mut(extensoes, "prevc").insert("ativa".into(), json!(true));
    }
    let regras = ler_texto(&dir_modelos.join("regras.md")).map_err(|e| e.to_string())?;
    let destino = projeto.join(".claude").join("roteador");
    let mut relatorio = Vec::new();
    gravar(
        &destino.join("config.json"),
        &format!("{}\n", formato::recuado(&config, 2)),
        forcar,
        &mut relatorio,
        false,
    )?;
    gravar(
        &destino.join("regras.md"),
        &regras,
        forcar,
        &mut relatorio,
        false,
    )?;
    gravar(
        &destino.join(".gitignore"),
        GITIGNORE_ESTADO,
        forcar,
        &mut relatorio,
        false,
    )?;
    // Só a primeira vez, mesmo com `--forcar`: o arquivo guarda a chave do usuário.
    let env = destino.join(".env");
    if env.exists() {
        relatorio.push(format!("mantido  {}", exibir(&env)));
    } else {
        let exemplo = ler_texto(&dir_modelos.join("env.exemplo")).map_err(|e| e.to_string())?;
        crate::armazem::gravar_atomico(&env, &destino.join(".env.tmp"), exemplo.as_bytes())
            .map_err(|e| format!("falha ao gravar {}: {e}", exibir(&env)))?;
        relatorio.push(format!(
            "gravado  {} (ponha a chave do classificador aqui; fica fora do git)",
            exibir(&env)
        ));
    }
    relatorio.push(format!("catálogo: {}", fontes.join(", ")));
    Ok(relatorio)
}

/// Caminhos resolvidos agora, para o timer (que não roda dentro do Claude Code).
fn ambiente_do_agendador(projeto: Option<&Path>) -> Vec<(String, String)> {
    let c = caminhos::resolver();
    let mut ambiente = vec![(
        "ROTEADOR_CONTINUIDADE_DIR".to_string(),
        exibir(&c.continuidade),
    )];
    if let Some(p) = projeto {
        ambiente.push(("CLAUDE_PROJECT_DIR".into(), exibir(p)));
    }
    ambiente
}

/// Executa (com `--aplicar`) ou só mostra os comandos; para no primeiro que falhar.
fn comandos(lista: &[Vec<String>], aplicar: bool) -> (Vec<String>, i32) {
    let mut relatorio = Vec::new();
    for cmd in lista {
        let linha = cmd.join(" ");
        if !aplicar {
            relatorio.push(format!("para ativar: {linha}"));
            continue;
        }
        let Some((programa, args)) = cmd.split_first() else {
            continue;
        };
        let codigo = (|| -> std::io::Result<i32> {
            let mut filho = Command::new(programa)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            let limite = Instant::now() + Duration::from_secs(60);
            loop {
                if let Some(s) = filho.try_wait()? {
                    return Ok(s.code().unwrap_or(1));
                }
                if Instant::now() >= limite {
                    let _ = filho.kill();
                    let _ = filho.wait();
                    return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "60 s"));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        })();
        match codigo {
            Ok(c) => {
                relatorio.push(format!("executado ({c}): {linha}"));
                if c != 0 {
                    return (relatorio, c);
                }
            }
            Err(e) => {
                relatorio.push(format!("falhou ao executar: {linha} ({e})"));
                return (relatorio, 1);
            }
        }
    }
    (relatorio, 0)
}

fn instalar_agendador(
    ag: Agendador,
    projeto: Option<&Path>,
    destino: Option<&Path>,
    intervalo_min: i64,
    aplicar: bool,
) -> Result<(Vec<String>, i32), String> {
    let pasta = destino
        .map(Path::to_path_buf)
        .unwrap_or_else(|| ag.destino_padrao());
    // O lançador do canal tem caminho fixo; o binário de uma versão some depois dela.
    let exe = match Canal::de(&caminhos::resolver()).lancador_pronto() {
        Some(l) => l,
        None => std::env::current_exe().map_err(|e| e.to_string())?,
    };
    let executavel = vec![exibir(&exe), "verificar".to_string()];
    let mut relatorio = Vec::new();
    for (arquivo, texto) in ag.arquivos(&executavel, &ambiente_do_agendador(projeto), intervalo_min)
    {
        let utf16 = arquivo.ends_with(".xml");
        gravar(&pasta.join(&arquivo), &texto, true, &mut relatorio, utf16)?;
    }
    let (feito, codigo) = comandos(&ag.comandos_ativar(&pasta), aplicar);
    relatorio.extend(feito);
    Ok((relatorio, codigo))
}

fn remover_agendador(
    ag: Agendador,
    destino: Option<&Path>,
    aplicar: bool,
) -> Result<(Vec<String>, i32), String> {
    let pasta = destino
        .map(Path::to_path_buf)
        .unwrap_or_else(|| ag.destino_padrao());
    let (mut relatorio, codigo) = comandos(&ag.comandos_remover(), aplicar);
    for (arquivo, _) in ag.arquivos(&[], &[], 5) {
        let caminho = pasta.join(arquivo);
        if caminho.exists() {
            std::fs::remove_file(&caminho)
                .map_err(|e| format!("falha ao remover {}: {e}", exibir(&caminho)))?;
            relatorio.push(format!("removido {}", exibir(&caminho)));
        }
    }
    Ok((relatorio, codigo))
}

/// Aponta para `lancador` os agendadores que este instalador gerou; arquivo escrito à mão fica
/// como está. Devolve o que fez, para o usuário.
pub fn trocar_binario_do_agendador(lancador: &Path) -> Vec<String> {
    let mut linhas = Vec::new();
    for (ag, arquivo) in [
        (Agendador::Systemd { usuario: false }, "service"),
        (Agendador::Systemd { usuario: true }, "service"),
        (Agendador::Cron, "cron"),
        (Agendador::Schtasks, "xml"),
    ] {
        let pasta = ag.destino_padrao();
        let caminho = pasta.join(format!("{NOME}.{arquivo}"));
        let Ok(bytes) = std::fs::read(&caminho) else {
            continue;
        };
        let utf16 = bytes.starts_with(&[0xFF, 0xFE]);
        let texto = if utf16 {
            let pares: Vec<u16> = bytes[2..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| u16::from_le_bytes(*p))
                .collect();
            String::from_utf16_lossy(&pares)
        } else {
            String::from_utf8_lossy(&bytes).into_owned()
        };
        let Some(novo) = com_outro_binario(ag, &texto, lancador) else {
            linhas.push(format!(
                "{} não foi gerado pelo instalador: troque nele o executável por {}",
                exibir(&caminho),
                exibir(lancador)
            ));
            continue;
        };
        match gravar(&caminho, &novo, true, &mut linhas, utf16) {
            Ok(_) => linhas.extend(comandos(&ag.comandos_ativar(&pasta), true).0),
            Err(e) => linhas.push(e),
        }
    }
    linhas
}

/// O texto do agendador com `lancador` no lugar do executável; `None` se não é do instalador.
fn com_outro_binario(ag: Agendador, texto: &str, lancador: &Path) -> Option<String> {
    let programa = exibir(lancador);
    let (gerado, padrao, novo) = match ag {
        Agendador::Systemd { .. } => (
            texto.starts_with("# Gerado por `roteador instalar"),
            r"(?m)^(ExecStart=).* verificar$",
            aspas_shell(&programa),
        ),
        Agendador::Cron => (
            texto.contains(MARCA_CRON),
            r"( )(?:'[^']*'|[^\s']+) verificar\b",
            aspas_shell(&programa),
        ),
        Agendador::Schtasks => (
            true,
            r#"( )(?:"[^"]*"|[^\s"]+) verificar\b"#,
            if programa.contains(' ') {
                format!("\"{}\"", escapar_xml(&programa))
            } else {
                escapar_xml(&programa)
            },
        ),
    };
    let re = regex::Regex::new(padrao).ok()?;
    (gerado && re.is_match(texto)).then(|| {
        re.replace(texto, |c: &regex::Captures<'_>| {
            format!("{}{novo} verificar", &c[1])
        })
        .into_owned()
    })
}

// ------------------------------------------------------------ argumentos
#[derive(Default)]
struct Args {
    projeto: Option<PathBuf>,
    forcar: bool,
    agendador: Option<String>,
    remover: Option<String>,
    usuario: bool,
    destino: Option<PathBuf>,
    intervalo_min: Option<String>,
    aplicar: bool,
}

const ESCOLHAS: [&str; 3] = ["systemd", "cron", "schtasks"];

fn ler_args(argv: &[String]) -> Result<Args, i32> {
    let mut a = Args::default();
    let mut estranhos: Vec<String> = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let bruto = &argv[i];
        let (nome, valor_junto) = match bruto.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n.to_string(), Some(v.to_string())),
            _ => (bruto.clone(), None),
        };
        let com_valor = [
            "--projeto",
            "--agendador",
            "--remover-agendador",
            "--destino-agendador",
            "--intervalo-min",
        ];
        if com_valor.contains(&nome.as_str()) {
            let valor = match valor_junto {
                Some(v) => v,
                None => match argv
                    .get(i + 1)
                    .filter(|v| !v.starts_with('-') || v.len() == 1)
                {
                    Some(v) => {
                        i += 1;
                        v.clone()
                    }
                    None => {
                        return Err(erro_uso(&format!("argument {nome}: expected one argument")))
                    }
                },
            };
            match nome.as_str() {
                "--projeto" => a.projeto = Some(PathBuf::from(valor)),
                "--destino-agendador" => a.destino = Some(PathBuf::from(valor)),
                "--intervalo-min" => a.intervalo_min = Some(valor),
                outro => {
                    if !ESCOLHAS.contains(&valor.as_str()) {
                        return Err(erro_uso(&format!(
                            "argument {outro}: invalid choice: '{valor}' (choose from 'systemd', 'cron', 'schtasks')"
                        )));
                    }
                    if outro == "--agendador" {
                        a.agendador = Some(valor);
                    } else {
                        a.remover = Some(valor);
                    }
                }
            }
        } else {
            match bruto.as_str() {
                "-h" | "--help" => {
                    println!("{USO}\n{AJUDA}");
                    return Err(0);
                }
                "--forcar" => a.forcar = true,
                "--usuario" => a.usuario = true,
                "--aplicar" => a.aplicar = true,
                _ => estranhos.push(bruto.clone()),
            }
        }
        i += 1;
    }
    if !estranhos.is_empty() {
        return Err(erro_uso(&format!(
            "unrecognized arguments: {}",
            estranhos.join(" ")
        )));
    }
    Ok(a)
}

/// `roteador instalar ...`.
pub fn main(argv: &[String]) -> i32 {
    let a = match ler_args(argv) {
        Ok(a) => a,
        Err(codigo) => return codigo,
    };
    let intervalo_min = match a.intervalo_min.as_deref() {
        None => 5,
        Some(t) => match t.trim().parse::<i64>() {
            Ok(n) => n,
            Err(_) => {
                return erro_uso(&format!(
                    "argument --intervalo-min: invalid int value: '{t}'"
                ))
            }
        },
    };
    if a.projeto.is_none() && a.agendador.is_none() && a.remover.is_none() {
        return erro_uso("informe --projeto, --agendador ou --remover-agendador");
    }
    if !(1..=59).contains(&intervalo_min) {
        return erro_uso("--intervalo-min entre 1 e 59");
    }
    let projeto = a.projeto.as_deref().map(resolver);
    let mut linhas: Vec<String> = Vec::new();
    let mut codigo = 0;
    if let Some(p) = &projeto {
        if !p.is_dir() {
            return erro_uso(&format!("projeto não existe: {}", exibir(p)));
        }
        match instalar_projeto(p, a.forcar) {
            Ok(r) => linhas.extend(r),
            Err(e) => {
                eprintln!("roteador instalar: {e}");
                return 1;
            }
        }
        let c = crate::caminhos::resolver_em(Some(p.clone()));
        if let Ok(config) = crate::roteador::carregar_config(&c) {
            crate::economia::aplicar_limites(&c, &config);
        }
        linhas.push("no Claude Code (uma vez por projeto):".into());
        linhas.extend(PASSOS_PLUGIN.iter().map(|c| format!("  {c}")));
    }
    if let Some(nome) = &a.agendador {
        let Some(ag) = Agendador::de_nome(nome, a.usuario) else {
            return erro_uso("agendador desconhecido");
        };
        match instalar_agendador(
            ag,
            projeto.as_deref(),
            a.destino.as_deref(),
            intervalo_min,
            a.aplicar,
        ) {
            Ok((feito, c)) => {
                linhas.extend(feito);
                codigo = c;
            }
            Err(e) => {
                eprintln!("roteador instalar: {e}");
                return 1;
            }
        }
    }
    if let Some(nome) = &a.remover {
        let Some(ag) = Agendador::de_nome(nome, a.usuario) else {
            return erro_uso("agendador desconhecido");
        };
        match remover_agendador(ag, a.destino.as_deref(), a.aplicar) {
            Ok((feito, c)) => {
                linhas.extend(feito);
                codigo = c;
            }
            Err(e) => {
                eprintln!("roteador instalar: {e}");
                return 1;
            }
        }
    }
    println!("{}", linhas.join("\n"));
    codigo
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod testes {
    use super::*;

    #[test]
    fn falha_de_escrita_interrompe() {
        let base = std::env::temp_dir().join(format!("roteador-gravar-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let arquivo = base.join("arquivo");
        std::fs::write(&arquivo, "x").unwrap();
        let mut relatorio = Vec::new();
        // Pasta-mãe é um arquivo: a escrita falha e nada é relatado como gravado.
        let r = gravar(&arquivo.join("filho"), "y", true, &mut relatorio, false);
        assert!(r.unwrap_err().starts_with("falha ao gravar "));
        assert!(relatorio.is_empty());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn agendador_gerado_passa_a_chamar_o_lancador() {
        let (antigo, novo) = (
            Path::new("/a b/v1/roteador"),
            Path::new("/c d/bin/roteador"),
        );
        let gerar = |ag: Agendador, exe: &Path| {
            let executavel = [exibir(exe), "verificar".to_string()];
            let ambiente = [("PATH".to_string(), "/usr/bin".to_string())];
            ag.arquivos(&executavel, &ambiente, 5)
                .into_iter()
                .find(|(nome, _)| !nome.ends_with(".timer"))
                .unwrap()
                .1
        };
        for ag in [
            Agendador::Systemd { usuario: false },
            Agendador::Cron,
            Agendador::Schtasks,
        ] {
            // Trocar o binário dá o mesmo texto que instalar com o lançador.
            assert_eq!(
                com_outro_binario(ag, &gerar(ag, antigo), novo).unwrap(),
                gerar(ag, novo)
            );
        }
        let a_mao = "[Service]\nExecStart=/x/roteador verificar\n";
        let ag = Agendador::Systemd { usuario: false };
        assert_eq!(com_outro_binario(ag, a_mao, novo), None);
    }

    #[test]
    fn aspas_so_quando_preciso() {
        assert_eq!(aspas_shell(""), "''");
        assert_eq!(aspas_shell("/usr/bin/x"), "/usr/bin/x");
        assert_eq!(aspas_shell("a b"), "'a b'");
        assert_eq!(aspas_shell("it's"), "'it'\"'\"'s'");
        assert_eq!(aspas_shell("ação"), "'ação'");
    }

    #[test]
    fn systemd_grava_caminhos_resolvidos() {
        let arquivos = Agendador::Systemd { usuario: false }.arquivos(
            &["/plugin/bin/roteador".into(), "verificar".into()],
            &[
                (
                    "ROTEADOR_CONTINUIDADE_DIR".into(),
                    "/root/.claude/rc".into(),
                ),
                ("CLAUDE_PROJECT_DIR".into(), "/p com espaço".into()),
            ],
            5,
        );
        let service = &arquivos[0].1;
        assert!(service.contains("ExecStart=/plugin/bin/roteador verificar\n"));
        assert!(service.contains(
            "Environment=\"CLAUDE_PROJECT_DIR=/p com espaço\"\nEnvironment=\"ROTEADOR_CONTINUIDADE_DIR="
        ));
        assert!(service.contains("KillMode=process"));
        assert!(arquivos[1].1.contains("OnCalendar=*:0/5\n"));
    }

    #[test]
    fn schtasks_escapa_o_xml() {
        let xml = &Agendador::Schtasks.arquivos(
            &["C:\\p q\\roteador.exe".into(), "verificar".into()],
            &[("A".into(), "x&y".into())],
            15,
        )[0]
        .1;
        assert!(xml.contains(
            "<Arguments>/c set \"A=x&amp;y\" &amp;&amp; \"C:\\p q\\roteador.exe\" verificar</Arguments>"
        ));
        assert!(xml.contains("PT15M"));
    }

    #[test]
    fn argumentos() {
        assert_eq!(ler_args(&["--bla".into()]).err(), Some(2));
        assert_eq!(ler_args(&["--agendador".into(), "x".into()]).err(), Some(2));
        assert_eq!(ler_args(&["--projeto".into()]).err(), Some(2));
        let a = ler_args(&["--projeto=/tmp".into(), "--agendador".into(), "cron".into()]).unwrap();
        assert_eq!(a.projeto, Some(PathBuf::from("/tmp")));
        assert_eq!(a.agendador.as_deref(), Some("cron"));
    }
}
