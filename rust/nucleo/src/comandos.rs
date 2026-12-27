//! Senha em argumento de linha de comando: `curl -u usuario:X`, `mysql -pX`,
//! `sshpass -p X` e `redis-cli -a X`.
//!
//! Uma passada só: cada busca continua de onde a anterior parou, então o tempo cresce com o
//! tamanho do texto, e não com o número de argumentos vezes o tamanho.

use crate::shell::Leitor;
use regex::Regex;
use std::sync::OnceLock;

pub(crate) const TROCA: &str = "<segredo>";

/// O comando vai do nome ao fim da linha, incluída a continuação com `\`.
macro_rules! ate_o_fim_da_linha {
    () => {
        r"(?:\\\r?\n|[^\n])*"
    };
}

type Celula = OnceLock<Option<Regex>>;

fn padrao(celula: &'static Celula, texto: &str) -> Option<&'static Regex> {
    // Padrões fixos e testados: uma falha aqui é erro de programação, não de entrada.
    celula.get_or_init(|| Regex::new(texto).ok()).as_ref()
}

fn curl() -> Option<&'static Regex> {
    static C: Celula = OnceLock::new();
    padrao(&C, concat!(r"\b[Cc]url\b", ate_o_fim_da_linha!()))
}

/// `-u` e o proxy (`-U`), sozinhos ou no fim de um grupo (`-su`), também entre aspas.
fn opcao_curl() -> Option<&'static Regex> {
    static C: Celula = OnceLock::new();
    padrao(
        &C,
        r#"\s(?:\\*["'])?(?:-[A-Za-z0-9]*?[uU]|--user|--proxy-user)"#,
    )
}

fn mysql() -> Option<&'static Regex> {
    static C: Celula = OnceLock::new();
    padrao(
        &C,
        concat!(r"(?i-u:\b(?:mysql|mariadb)[\w-]*)", ate_o_fim_da_linha!()),
    )
}

/// `-pX`, sem espaço (com espaço, o cliente pergunta a senha), também entre aspas.
fn opcao_mysql() -> Option<&'static Regex> {
    static C: Celula = OnceLock::new();
    padrao(&C, r#"\s(?:\\*["'])?-p"#)
}

/// Só até o `-p` do próprio `sshpass`: o que vem depois é do comando que ele executa.
fn sshpass() -> Option<&'static Regex> {
    static C: Celula = OnceLock::new();
    padrao(
        &C,
        r#"(?i-u:\bsshpass)(?:\s+-(?:[ev]+|[fdP]\s*[^\s-]\S*))*\s+(?:\\*["'])?-p"#,
    )
}

fn redis() -> Option<&'static Regex> {
    static C: Celula = OnceLock::new();
    padrao(&C, concat!(r"(?i-u:\bredis-cli\b)", ate_o_fim_da_linha!()))
}

fn opcao_redis() -> Option<&'static Regex> {
    static C: Celula = OnceLock::new();
    padrao(&C, r#"\s(?:\\*["'])?-a"#)
}

/// O comando depois da quebra de linha de um JSON (`\nmysql -pX`): ali, o `n` é do escape, e o nome
/// não começa uma palavra.
fn curl_escapado() -> Option<&'static Regex> {
    static C: Celula = OnceLock::new();
    padrao(&C, concat!(r"\\[nrt][Cc]url\b", ate_o_fim_da_linha!()))
}

fn mysql_escapado() -> Option<&'static Regex> {
    static C: Celula = OnceLock::new();
    padrao(
        &C,
        concat!(
            r"\\[nrt](?i-u:(?:mysql|mariadb)[\w-]*)",
            ate_o_fim_da_linha!()
        ),
    )
}

fn sshpass_escapado() -> Option<&'static Regex> {
    static C: Celula = OnceLock::new();
    padrao(
        &C,
        r#"\\[nrt](?i-u:sshpass)(?:\s+-(?:[ev]+|[fdP]\s*[^\s-]\S*))*\s+(?:\\*["'])?-p"#,
    )
}

fn redis_escapado() -> Option<&'static Regex> {
    static C: Celula = OnceLock::new();
    padrao(
        &C,
        concat!(r"\\[nrt](?i-u:redis-cli\b)", ate_o_fim_da_linha!()),
    )
}

type Padrao = fn() -> Option<&'static Regex>;

/// Um comando que leva senha na linha.
pub(crate) struct Comando {
    /// Sem nenhum destes, em minúsculas, no texto, o comando não está nele.
    pub(crate) nomes: &'static [&'static str],
    comando: Padrao,
    escapado: Padrao,
    opcao: Padrao,
    valor: Valor,
    /// O valor é `usuario:senha`.
    usuario: bool,
}

pub(crate) const COMANDOS: [Comando; 4] = [
    Comando {
        nomes: &["curl"],
        comando: curl,
        escapado: curl_escapado,
        opcao: opcao_curl,
        valor: valor_curl,
        usuario: true,
    },
    Comando {
        nomes: &["mysql", "mariadb"],
        comando: mysql,
        escapado: mysql_escapado,
        opcao: opcao_mysql,
        valor: valor_mysql,
        usuario: false,
    },
    Comando {
        nomes: &["sshpass"],
        comando: sshpass,
        escapado: sshpass_escapado,
        opcao: opcao_mysql,
        valor: valor_sshpass,
        usuario: false,
    },
    Comando {
        nomes: &["redis-cli"],
        comando: redis,
        escapado: redis_escapado,
        opcao: opcao_redis,
        valor: valor_separado,
        usuario: false,
    },
];

impl Comando {
    /// Início e fim de cada senha, lendo só a linha dela.
    pub(crate) fn senhas(&self, texto: &str) -> Vec<(usize, usize)> {
        achar(texto, (self.comando)(), (self.opcao)(), self.valor)
            .into_iter()
            .filter(|s| s.fim > s.inicio)
            .map(|s| (s.inicio, s.fim))
            .collect()
    }

    /// As senhas que a gramática do shell leva além do que `senhas` acha.
    pub(crate) fn alem_da_linha(&self, leituras: &mut Leituras) -> Vec<(usize, usize)> {
        let texto = leituras.texto;
        let mut lista = Vec::new();
        for (comando, escape) in [((self.comando)(), 0), ((self.escapado)(), 2)] {
            for s in achar(texto, comando, (self.opcao)(), self.valor) {
                // Depois de um escape, a leitura da linha não tem o que preservar: ela só vale se o
                // shell não disser nada.
                let lido = if escape > 0 { s.inicio } else { s.fim };
                let fim = leituras.fim(s.comando + escape, s.opcao, s.inicio, lido);
                let fim = if fim > lido { fim } else { s.fim };
                let novo = fim > s.fim || (escape > 0 && fim > s.inicio);
                let valor = texto.get(s.inicio..fim).unwrap_or_default();
                if novo && (!self.usuario || tem_senha(valor)) {
                    lista.push((s.inicio, fim));
                }
            }
        }
        lista
    }
}

/// Leituras do mesmo texto pela gramática do shell, feitas só quando pedidas.
pub(crate) struct Leituras<'a> {
    texto: &'a str,
    /// Começo e fim do corpo de cada heredoc.
    corpos: Vec<(usize, usize)>,
    inteiro: Option<Leitor>,
    corpo: Option<(usize, Leitor)>,
    linha: Option<(usize, usize, Leitor)>,
}

impl<'a> Leituras<'a> {
    pub(crate) fn novas(texto: &'a str) -> Leituras<'a> {
        Leituras {
            texto,
            corpos: heredocs(texto),
            inteiro: None,
            corpo: None,
            linha: None,
        }
    }

    /// Fim da senha: o mais distante entre `lido` e o que o shell diria no texto inteiro, no corpo
    /// do heredoc e na linha. Uma aspa sem par, comum na prosa, estraga umas leituras e não as
    /// outras. Senha não tem quebra de linha, e só pontuação a mais é da frase.
    fn fim(&mut self, comando: usize, opcao: usize, valor: usize, lido: usize) -> usize {
        let texto = self.texto;
        let inteiro = self
            .inteiro
            .get_or_insert_with(|| Leitor::novo(texto))
            .fim(comando, opcao, valor);

        let n = self.corpos.partition_point(|c| c.1 <= opcao);
        let corpo = self.corpos.get(n).filter(|c| c.0 <= comando).copied();
        let corpo = corpo.and_then(|(de, ate)| {
            if self.corpo.as_ref().is_none_or(|(lido, _)| *lido != de) {
                self.corpo = Some((de, Leitor::novo(texto.get(de..ate)?)));
            }
            let (_, leitor) = self.corpo.as_mut()?;
            Some(leitor.fim(comando - de, opcao - de, valor - de)? + de)
        });

        if self
            .linha
            .as_ref()
            .is_none_or(|l| !(l.0..=l.1).contains(&comando))
        {
            let de = texto
                .get(..comando)
                .and_then(|t| t.rfind('\n'))
                .map_or(0, |q| q + 1);
            let ate = fim_da_linha(texto, comando);
            let leitor = Leitor::novo(texto.get(de..ate).unwrap_or_default());
            self.linha = Some((de, ate, leitor));
        }
        let linha = self.linha.as_mut().and_then(|(de, ate, leitor)| {
            let de = *de;
            (valor < *ate)
                .then(|| leitor.fim(comando - de, opcao - de, valor - de))
                .flatten()
                .map(|f| f + de)
        });

        [inteiro, corpo, linha]
            .into_iter()
            .flatten()
            .filter(|f| {
                texto
                    .get(lido..*f)
                    .is_some_and(|a| a.contains(char::is_alphanumeric) && !a.contains('\n'))
            })
            .fold(lido, usize::max)
    }
}

/// Fim da linha em que está `i`, incluídas as continuações com `\`.
fn fim_da_linha(texto: &str, mut i: usize) -> usize {
    while let Some(q) = texto.get(i..).and_then(|t| t.find('\n')) {
        let antes = texto.get(i..i + q).unwrap_or_default();
        if !antes.trim_end_matches('\r').ends_with('\\') {
            return i + q;
        }
        i += q + 1;
    }
    texto.len()
}

/// Corpo de cada `<<EOF`, `<<-EOF`, `<<'EOF'` e `<<"EOF"`: as aspas dele não são do comando.
fn heredocs(texto: &str) -> Vec<(usize, usize)> {
    /// Cada abertura sem fim custa uma leitura do resto do texto.
    const TETO: usize = 64;
    static C: Celula = OnceLock::new();
    let mut corpos = Vec::new();
    if !texto.contains("<<") {
        return corpos;
    }
    let Some(re) = padrao(&C, r#"<<-?[ \t]*(?:\\|["'])?([A-Za-z_]\w*)["']?[^\n]*\n"#) else {
        return corpos;
    };
    let mut pos = 0;
    for _ in 0..TETO {
        let Some(c) = re.captures_at(texto, pos) else {
            break;
        };
        let (Some(abre), Some(nome)) = (c.get(0), c.get(1)) else {
            break;
        };
        pos = abre.end();
        let mut fim = pos;
        for linha in texto.get(pos..).unwrap_or_default().split_inclusive('\n') {
            if linha.trim() == nome.as_str() {
                corpos.push((pos, fim));
                pos = fim;
                break;
            }
            fim += linha.len();
        }
    }
    corpos
}

/// Aspa e o nível de escape dela: `"` é 0, `\"` é 1 (JSON dentro de texto), `\\\"` é 2.
#[derive(Clone, Copy, PartialEq)]
struct Aspa {
    nivel: u32,
    tipo: u8,
}

impl Aspa {
    /// Lê a sequência de barras e a aspa que vier depois dela, em `i`. Devolve o fim do que leu.
    /// Barras a mais são barras escapadas antes da aspa: `\\"` é uma barra e a aspa de nível 0.
    fn ler(b: &[u8], i: usize) -> (Option<Aspa>, usize) {
        let barras = b.iter().skip(i).take_while(|c| **c == b'\\').count();
        let fim = i + barras;
        match b.get(fim) {
            Some(&tipo @ (b'"' | b'\'')) => {
                let nivel = barras.trailing_ones();
                (Some(Aspa { nivel, tipo }), fim + 1)
            }
            _ => (None, fim),
        }
    }

    /// Bytes da aspa com as barras que a escapam.
    fn tamanho(self) -> usize {
        1 << self.nivel
    }
}

/// Aspas abertas no ponto `lido`, desde o começo da linha.
#[derive(Default)]
pub(crate) struct Abertas {
    lido: usize,
    pilha: Vec<Aspa>,
}

impl Abertas {
    fn avancar(&mut self, b: &[u8], ate: usize) {
        while self.lido < ate {
            match b.get(self.lido) {
                Some(b'\\' | b'"' | b'\'') => {
                    let (aspa, fim) = Aspa::ler(b, self.lido);
                    let aspa =
                        aspa.filter(|a| self.pilha.contains(a) || !apostrofo(b, self.lido, fim));
                    self.lido = fim;
                    if let Some(aspa) = aspa {
                        match self.pilha.iter().position(|a| *a == aspa) {
                            Some(p) => self.pilha.truncate(p),
                            None => self.pilha.push(aspa),
                        }
                    } else if matches!(b.get(fim), Some(b'\n')) {
                        // Continuação da linha.
                        self.lido += 1;
                    } else if b.get(fim..fim + 2) == Some(b"\r\n") {
                        self.lido += 2;
                    }
                }
                Some(b'\n') => {
                    self.pilha.clear();
                    self.lido += 1;
                }
                _ => self.lido += 1,
            }
        }
    }
}

/// Fim da palavra do shell que é o valor de uma atribuição (`X_PWD=a'b c'`, `X_PWD=a\ b`), com `de`
/// logo depois do `=`. `None` quando a leitura não é segura: aspa que não fecha perto, na mesma
/// linha ("PWD=it's"), ou chamada de função (`senha=ler("a b")`).
pub(crate) fn fim_da_atribuicao(texto: &str, de: usize, abertas: &mut Abertas) -> Option<usize> {
    /// Bytes lidos adiante: sem teto, cada atribuição releria a linha.
    const TETO: usize = 512;
    let b = texto.as_bytes();
    abertas.avancar(b, de);
    let mut trecho: Option<Aspa> = None;
    let mut i = de;
    while let Some(c) = texto.get(i..).and_then(|t| t.chars().next()) {
        if i - de > TETO {
            return None;
        }
        if c == '\n'
            || (trecho.is_none() && (c.is_whitespace() || matches!(c, ';' | '&' | '|' | ')')))
        {
            break;
        }
        if trecho.is_none() && c == '(' {
            return None;
        }
        if !matches!(c, '\\' | '"' | '\'') {
            i += c.len_utf8();
            continue;
        }
        let (aspa, fim) = Aspa::ler(b, i);
        let Some(aspa) = aspa else {
            // `\ ` é um espaço dentro da palavra.
            i = fim + usize::from(b.get(fim) == Some(&b' '));
            continue;
        };
        let de_fora = abertas.pilha.contains(&aspa) && encerra(texto, fim);
        match trecho {
            Some(t) if t == aspa => trecho = None,
            Some(_) if de_fora => return None,
            Some(_) => {}
            None if de_fora => return Some(fim - aspa.tamanho()),
            None => trecho = Some(aspa),
        }
        i = fim;
    }
    trecho.is_none().then_some(i)
}

/// Onde acaba o valor sem aspas em `de..ate`: antes da aspa que fecha o texto de fora, se logo depois
/// dela o JSON continua ou a palavra termina (`{"c":"export X_PWD=x"}`). Sem ela, em `ate`.
pub(crate) fn antes_da_aspa_de_fora(
    texto: &str,
    de: usize,
    ate: usize,
    abertas: &mut Abertas,
) -> usize {
    let b = texto.as_bytes();
    let valor = texto.get(de..ate).unwrap_or_default();
    if !valor.contains(['"', '\'']) {
        return ate;
    }
    abertas.avancar(b, de);
    let mut i = de;
    while let Some(p) = texto.get(i..ate).and_then(|t| t.find(['\\', '"', '\''])) {
        let (aspa, fim) = Aspa::ler(b, i + p);
        i = fim;
        let Some(aspa) = aspa.filter(|a| abertas.pilha.contains(a)) else {
            continue;
        };
        if fim <= ate && continua_o_json(texto.get(fim..).unwrap_or_default()) {
            return (fim - aspa.tamanho()).max(de);
        }
    }
    ate
}

/// O que vem depois da aspa que fecha um texto: fim da palavra, `}`, `]` ou a vírgula e o próximo
/// valor.
fn continua_o_json(resto: &str) -> bool {
    match resto.chars().next() {
        None | Some('}' | ']') => true,
        Some(',') => resto[1..].trim_start().starts_with(['"', '{', '[']),
        Some(c) => c.is_whitespace(),
    }
}

/// O `'` de "don't" e "d'água", entre letras, não abre um texto; nem a aspa solta no fim de uma
/// palavra (`27" e`).
fn apostrofo(b: &[u8], i: usize, fim: usize) -> bool {
    let letra = |c: Option<&u8>| c.is_some_and(|c| c.is_ascii_alphanumeric() || !c.is_ascii());
    letra(i.checked_sub(1).and_then(|a| b.get(a)))
        && (b.get(fim).is_none_or(u8::is_ascii_whitespace)
            || (b.get(i) == Some(&b'\'') && letra(b.get(fim))))
}

/// Pula espaços e a continuação de linha entre a opção e o valor, também a escapada em JSON
/// (`\\\n`). Sem a barra, a linha seguinte é outro comando ou prosa.
fn pular_espacos(texto: &str) -> &str {
    let espaco = |c: char| c.is_whitespace() && !matches!(c, '\n' | '\r');
    let mut resto = texto.trim_start_matches(espaco);
    loop {
        let depois = resto.trim_start_matches('\\');
        let quebra = depois.trim_start_matches(['\r', '\n']);
        let quebra = if quebra.len() == depois.len() {
            depois.strip_prefix('n').unwrap_or(depois)
        } else {
            quebra
        };
        if depois.len() == resto.len() || quebra.len() == depois.len() {
            return resto;
        }
        resto = quebra.trim_start_matches(espaco);
    }
}

/// Onde começa e termina o trecho a trocar, dado o casamento da opção.
type Valor = fn(&str, usize, usize, &mut Abertas) -> Option<(usize, usize)>;

/// Uma senha achada na linha, com o começo do comando e da opção dela. É vazia se a linha não mostra
/// senha ali, o que o shell pode desmentir.
struct Senha {
    comando: usize,
    opcao: usize,
    inicio: usize,
    fim: usize,
}

fn achar(texto: &str, comando: Option<&Regex>, opcao: Option<&Regex>, valor: Valor) -> Vec<Senha> {
    let mut lista = Vec::new();
    let (Some(comando), Some(opcao)) = (comando, opcao) else {
        return lista;
    };
    let mut pos = 0;
    let mut abertas = Abertas::default();
    // A opção achada adiante serve aos comandos seguintes: buscar de novo a cada um seria reler.
    let mut proxima = opcao.find(texto);
    for c in comando.find_iter(texto) {
        pos = pos.max(c.start());
        loop {
            if proxima.is_some_and(|o| o.start() < pos) {
                proxima = opcao.find_at(texto, pos);
            }
            let Some(o) = proxima.filter(|o| o.start() <= c.end()) else {
                break;
            };
            pos = o.end();
            if let Some((inicio, fim)) = valor(texto, o.start(), o.end(), &mut abertas) {
                lista.push(Senha {
                    comando: c.start(),
                    opcao: o.start(),
                    inicio,
                    fim,
                });
                if fim > inicio {
                    pos = fim;
                }
            }
        }
        if proxima.is_none() {
            break;
        }
    }
    lista
}

/// Aspa que abre o argumento da opção (`"-pX"`); o casamento começa por um espaço.
fn aspa_do_argumento(texto: &str, inicio: usize) -> Option<Aspa> {
    let espaco = texto.get(inicio..)?.chars().next()?;
    Aspa::ler(texto.as_bytes(), inicio + espaco.len_utf8()).0
}

fn valor_mysql(
    texto: &str,
    opcao: usize,
    inicio: usize,
    abertas: &mut Abertas,
) -> Option<(usize, usize)> {
    if de_outro_programa(texto, opcao, inicio) || porta_por_extenso(texto.get(inicio..)?) {
        return None;
    }
    abertas.avancar(texto.as_bytes(), inicio);
    let aspa = aspa_do_argumento(texto, opcao);
    let fim = fim_do_valor(texto, inicio, &abertas.pilha, aspa);
    Some((inicio, fim))
}

/// `-port 3306`: a opção `--port` com um hífen só, e não a senha `ort`.
fn porta_por_extenso(depois_do_p: &str) -> bool {
    depois_do_p.strip_prefix("ort").is_some_and(|r| {
        r.strip_prefix('=')
            .unwrap_or_else(|| r.trim_start_matches([' ', '\t']))
            .starts_with(|c: char| c.is_ascii_digit())
            && !r.starts_with(|c: char| c.is_ascii_digit())
    })
}

/// As palavras entre o `ssh` e o `-p` são só opções e os valores delas? Depois do host, o `-p` pode
/// ser a senha do comando remoto (`ssh h client -uroot -p4821`).
fn antes_do_host<'a>(programa: &str, palavras: &mut impl Iterator<Item = &'a str>) -> bool {
    while let Some(palavra) = palavras.next() {
        let Some(letras) = palavra.strip_prefix('-') else {
            return false;
        };
        // `-i chave`, `-vi chave`: a última letra pede valor, que é a palavra seguinte.
        let pede_valor =
            |c: char| "BbcDEeFIiJLlmOoPpQRSWw".contains(c) || (c == 'M' && programa == "autossh");
        if letras.find(pede_valor) == letras.len().checked_sub(1) && !letras.is_empty() {
            palavras.next();
        }
    }
    true
}

/// O `-p` de um comando depois do `mysql`, na mesma linha (`mysql -pX; ssh -p22 h`). Só programas
/// conhecidos, com um valor que o `-p` deles aceita (`docker login -pX` leva senha), e sem aspa no
/// trecho: em `mysql -e "a; b" -pX`, o `;` é do argumento.
fn de_outro_programa(texto: &str, opcao: usize, inicio: usize) -> bool {
    /// Quanto se volta a partir da opção: sem teto, cada `-p` releria a linha.
    const TETO: usize = 200;
    let b = texto.as_bytes();
    let desde = opcao.saturating_sub(TETO);
    let Some(p) = b.get(desde..opcao).and_then(|t| {
        t.iter()
            .rposition(|c| matches!(c, b';' | b'&' | b'|' | b'\n'))
    }) else {
        return false;
    };
    let trecho = texto.get(desde + p + 1..opcao).unwrap_or_default();
    let mut palavras = trecho.split_whitespace().skip_while(|p| *p == "sudo");
    let programa = palavras.next().unwrap_or_default();
    let valor = texto
        .get(inicio..)
        .unwrap_or_default()
        .split(|c: char| {
            c.is_whitespace() || matches!(c, ';' | '&' | '|' | ')' | '"' | '\'' | '\\')
        })
        .next()
        .unwrap_or_default();
    let portas = |extras: &str| {
        valor
            .chars()
            .all(|c| c.is_ascii_digit() || extras.contains(c))
    };
    let programa = programa.rsplit('/').next().unwrap_or(programa);
    let aceita = match programa {
        "ssh" | "scp" | "sftp" | "autossh" | "mosh" => {
            valor.len() <= 5 && portas("") && antes_do_host(programa, &mut palavras)
        }
        "nmap" => portas(",-"),
        // `-p8080:80`; sem os dois-pontos, pode ser a senha do `login` ou de um cliente no contêiner.
        "docker" | "podman" => {
            let valor = valor.trim_end_matches("/tcp").trim_end_matches("/udp");
            valor.contains(':')
                && valor
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, ':' | '.' | '-'))
                && !palavras.any(|p| matches!(p, "login" | "exec"))
        }
        // Aqui `-p` não tem valor: no máximo, outras letras de opção (`mkdir -pv`).
        "mkdir" | "cp" | "rsync" | "install" => {
            valor.len() <= 3 && valor.chars().all(|c| c.is_ascii_lowercase())
        }
        _ => false,
    };
    let minusculas = trecho.to_ascii_lowercase();
    aceita
        && !trecho.contains(['"', '\'', '\\'])
        && !minusculas.contains("mysql")
        && !minusculas.contains("mariadb")
}

/// Valor junto da opção ou separado dela por espaço ou `=`.
fn valor_separado(
    texto: &str,
    opcao: usize,
    fim_da_opcao: usize,
    abertas: &mut Abertas,
) -> Option<(usize, usize)> {
    let b = texto.as_bytes();
    let mut aspa = aspa_do_argumento(texto, opcao);
    let mut inicio = fim_da_opcao;
    // `"-u" "ana:X"`: a aspa fecha antes do valor.
    if let (Some(a), (lida, fim)) = (aspa, Aspa::ler(b, inicio)) {
        if lida == Some(a) {
            aspa = None;
            inicio = fim;
        }
    }
    let resto = pular_espacos(texto.get(inicio..)?);
    let resto = resto.strip_prefix('=').map_or(resto, pular_espacos);
    inicio = texto.len() - resto.len();
    abertas.avancar(b, inicio);
    let fim = fim_do_valor(texto, inicio, &abertas.pilha, aspa);
    Some((inicio, fim))
}

/// Palavras que, depois de "use sshpass -p", continuam a frase.
const LIGACAO: [&str; 20] = [
    "para", "pra", "e", "ou", "é", "não", "com", "sem", "em", "no", "na", "porque", "quando", "to",
    "and", "or", "is", "with", "for", "when",
];

/// Outros programas que se chamam pelo `sshpass`; nome exato, para não casar com "sua" e "show".
const PROGRAMAS_COM_SENHA: [&str; 20] = [
    "mosh",
    "ansible",
    "ansible-playbook",
    "su",
    "env",
    "lftp",
    "curl",
    "psql",
    "mysql",
    "docker",
    "kubectl",
    "bash",
    "sh",
    "timeout",
    "nohup",
    "rclone",
    "restic",
    "borg",
    "unison",
    "telnet",
];

/// Há um programa seguido de opção (`-x`) ou de `usuario@host`, na mesma linha? Prosa não tem.
/// Em "-p ou -e", depois da palavra não vem programa.
fn tem_cara_de_comando(resto: &str) -> bool {
    /// Palavras lidas: sem teto, cada comando releria a linha.
    const TETO: usize = 8;
    let linha = resto.split('\n').next().unwrap_or_default();
    let mut palavras = linha
        .split_whitespace()
        .take(TETO)
        // O próximo `sshpass` é outro comando: a opção dele não conta.
        .take_while(|p| !p.contains("sshpass"));
    if palavras.next().is_none_or(|p| p.starts_with('-')) {
        return false;
    }
    palavras.any(|p| {
        let opcao = p.strip_prefix('-').is_some_and(|o| {
            o.trim_start_matches('-')
                .starts_with(|c: char| c.is_ascii_alphabetic())
        });
        let destino = p.split_once('@').is_some_and(|(u, h)| {
            !u.is_empty() && h.starts_with(|c: char| c.is_ascii_alphanumeric())
        });
        opcao || destino
    })
}

/// `sshpass -p para passar a senha` é uma frase; `sshpass -p para ssh x`, um comando.
fn valor_sshpass(
    texto: &str,
    opcao: usize,
    fim_da_opcao: usize,
    abertas: &mut Abertas,
) -> Option<(usize, usize)> {
    let (inicio, fim) = valor_separado(texto, opcao, fim_da_opcao, abertas)?;
    let entre = texto.get(fim_da_opcao..inicio)?;
    if entre.is_empty()
        || !entre.chars().all(|c| matches!(c, ' ' | '\t'))
        || !LIGACAO.contains(&texto.get(inicio..fim)?)
    {
        return Some((inicio, fim));
    }
    // Só a palavra seguinte, na mesma linha: ler o resto a cada comando seria reler o texto.
    let seguinte = texto
        .get(fim..)?
        .trim_start_matches([' ', '\t'])
        .split(char::is_whitespace)
        .next()
        .unwrap_or_default();
    let nome = seguinte.rsplit('/').next().unwrap_or(seguinte);
    let nome = nome.trim_start_matches(['"', '\'', '\\']);
    let programa = ["ssh", "scp", "sftp", "rsync", "sudo", "autossh", "git"]
        .iter()
        .any(|p| nome.starts_with(p))
        || PROGRAMAS_COM_SENHA.contains(&nome)
        || tem_cara_de_comando(texto.get(fim..)?);
    // O texto pode acabar aqui, ou a aspa de fora fechar: sem outra palavra, é a senha.
    let continua = seguinte.starts_with(|c: char| c.is_alphanumeric() || c == '-');
    let prosa = continua && !programa;
    (!prosa).then_some((inicio, fim))
}

fn valor_curl(
    texto: &str,
    opcao: usize,
    fim_da_opcao: usize,
    abertas: &mut Abertas,
) -> Option<(usize, usize)> {
    let (inicio, fim) = valor_separado(texto, opcao, fim_da_opcao, abertas)?;
    let com_senha = tem_senha(texto.get(inicio..fim)?);
    Some((inicio, if com_senha { fim } else { inicio }))
}

/// `curl -u ana` pergunta pela senha; `ana:X` a leva.
fn tem_senha(valor: &str) -> bool {
    valor
        .split_once(':')
        .is_some_and(|(_, senha)| senha.contains(|c| !matches!(c, '"' | '\'' | '\\')))
}

/// Depois da aspa em `i` vem algo que encerra um texto, e não a continuação da palavra?
/// Conta o separador logo depois dela e a pontuação que termina a palavra (`". Depois`, `"**`).
fn encerra(texto: &str, i: usize) -> bool {
    let separador = |t: &str| t.starts_with(|c| r#",:;|&<>)]}"'`\—–…"#.contains(c));
    let resto = texto.get(i..).unwrap_or_default();
    let depois = resto.trim_start_matches(['.', '!', '?', '…', '*', '_', '/', '—', '–']);
    depois.chars().next().is_none_or(char::is_whitespace) || separador(depois) || separador(resto)
}

/// Fim do valor que começa em `inicio`, lido como o shell lê: até o espaço fora de aspas. A aspa
/// que fecha um texto aberto antes do comando (o do JSON, o de `sh -c "…"`) não é do valor.
/// `trecho` é a aspa que abriu o argumento, se houver.
fn fim_do_valor(texto: &str, inicio: usize, abertas: &[Aspa], mut trecho: Option<Aspa>) -> usize {
    let b = texto.as_bytes();
    let mut no_argumento = trecho.is_some();
    // Onde o texto de fora terminaria se o trecho aberto nunca fechar (`-phunter's"`).
    let mut fora = None;
    let mut i = inicio;
    while let Some(c) = texto.get(i..).and_then(|t| t.chars().next()) {
        if c == '\n' || (trecho.is_none() && c.is_whitespace()) {
            break;
        }
        // O `;` no fim da palavra separa comandos; no meio dela, pode ser uma senha sem aspas.
        if c == ';'
            && trecho.is_none()
            && b.get(i.wrapping_sub(1)) != Some(&b'\\')
            && b.get(i + 1).is_none_or(u8::is_ascii_whitespace)
        {
            break;
        }
        if !matches!(c, '\\' | '"' | '\'') {
            i += c.len_utf8();
            continue;
        }
        let (aspa, fim) = Aspa::ler(b, i);
        let Some(aspa) = aspa else {
            // `\ ` é um espaço dentro da palavra.
            i = fim + usize::from(b.get(fim) == Some(&b' '));
            continue;
        };
        match trecho {
            Some(t) if t == aspa => {
                if no_argumento && encerra(texto, fim) {
                    return fim - aspa.tamanho();
                }
                no_argumento = false;
                trecho = None;
                fora = None;
            }
            // A aspa de fora, menos escapada, termina o texto inteiro mesmo com o trecho aberto.
            Some(t) if aspa.nivel < t.nivel && abertas.contains(&aspa) => {
                return fim - aspa.tamanho();
            }
            Some(_) if abertas.contains(&aspa) && encerra(texto, fim) => {
                fora = fora.or(Some(fim - aspa.tamanho()));
            }
            Some(_) => {}
            None if abertas.contains(&aspa) && encerra(texto, fim) => {
                return fim - aspa.tamanho();
            }
            None => trecho = Some(aspa),
        }
        i = fim;
    }
    fora.unwrap_or(i)
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::time::{Duration, Instant};

    /// Depois do `mysql`, o `-p` de outro programa só fica se for porta ou opção sem valor.
    #[test]
    fn opcao_p_de_outro_programa_so_fica_se_nao_for_senha() {
        use crate::mascarar::mascarar;
        for texto in [
            "mysql a; docker login -u ana -pQZ1 reg.io",
            "mysql a; docker exec -i db client -uroot -pQZ1",
            "mysql a && sudo podman login -pQZ1 reg.io",
            "mysql a; docker login -u ana -p4821 reg.io",
            "mysql a; docker login -u ana -p48:21 reg.io",
            "mysql a; ssh h client -uroot -pQZ1",
            "mysql a; ssh h client -uroot -p4821",
            "mysql a; ssh -v -i chave ana@h client -uroot -p4821",
            "mysql a; ssh -p22 h client -uroot -p4821",
            "mysql a; ssh -M h -p4821",
            "mysql a; mkdir -pQZ1",
        ] {
            let saida = mascarar(texto);
            for senha in ["QZ1", "4821", "48:21"] {
                assert!(!saida.contains(senha), "{texto} -> {saida}");
            }
        }
        for texto in [
            "mysql a; ssh -p22 h",
            "mysql a; ssh -p 22 h",
            "ssh -p22 h",
            "ssh -p 22 h",
            "mysql a; ssh -v -i chave -o A=b -l ana -p22 h",
            "mysql a; autossh -M 0 -p22 h",
            "mysql a; docker run -p8080:80 img",
            "mysql a; docker run -p127.0.0.1:53:53/udp img",
            "mysql a; mkdir -pv x",
            "mysql a; nmap -p80,443 h",
        ] {
            let saida = mascarar(texto);
            assert!(!saida.contains("<segredo>"), "{texto} -> {saida}");
        }
    }

    fn mascarar(texto: &str, qual: usize) -> String {
        let mut saida = String::new();
        let mut copiado = 0;
        for (inicio, fim) in COMANDOS[qual].senhas(texto) {
            saida.push_str(&texto[copiado..inicio]);
            saida.push_str(TROCA);
            copiado = fim;
        }
        saida + &texto[copiado..]
    }

    fn mascarar_curl(texto: &str) -> String {
        mascarar(texto, 0)
    }

    fn mascarar_mysql(texto: &str) -> String {
        mascarar(texto, 1)
    }

    fn mascarar_sshpass(texto: &str) -> String {
        mascarar(texto, 2)
    }

    fn mascarar_redis(texto: &str) -> String {
        mascarar(texto, 3)
    }

    #[test]
    fn os_padroes_compilam() {
        for re in [
            curl(),
            opcao_curl(),
            mysql(),
            opcao_mysql(),
            sshpass(),
            redis(),
            opcao_redis(),
            curl_escapado(),
            mysql_escapado(),
            sshpass_escapado(),
            redis_escapado(),
        ] {
            assert!(re.is_some());
        }
    }

    /// O valor sai inteiro, e só ele: o texto em volta fica como estava.
    #[test]
    fn so_o_valor_e_trocado() {
        for (texto, esperado) in [
            ("curl \"-uana:hunter\" x", "curl \"-u<segredo>\" x"),
            ("curl '-uana:duas palavras' x", "curl '-u<segredo>' x"),
            ("curl \"-u\" \"ana:hunter\" x", "curl \"-u\" <segredo> x"),
            ("curl '-u' ana:hunter x", "curl '-u' <segredo> x"),
            ("curl \"-su\" 'ana:hunter' x", "curl \"-su\" <segredo> x"),
            (
                "curl \"--user=ana:hunter\" x",
                "curl \"--user=<segredo>\" x",
            ),
            (
                "curl \"--proxy-user\" \"ana:hunter\" x",
                "curl \"--proxy-user\" <segredo> x",
            ),
            (
                r#"{"cmd":"curl \"-uana:hunter\" x","user":"ana"}"#,
                r#"{"cmd":"curl \"-u<segredo>\" x","user":"ana"}"#,
            ),
            (
                r#"{"cmd":"curl \"-u\" \"ana:hunter\"","user":"ana"}"#,
                r#"{"cmd":"curl \"-u\" <segredo>","user":"ana"}"#,
            ),
            (
                r#"{"cmd":"curl -u ana:hunter","user":"ana"}"#,
                r#"{"cmd":"curl -u <segredo>","user":"ana"}"#,
            ),
            (
                r#"{"cmd":"Rode \"curl -u ana:hunter\". Depois reinicie","user":"ana"}"#,
                r#"{"cmd":"Rode \"curl -u <segredo>\". Depois reinicie","user":"ana"}"#,
            ),
            // Aspa solta na prosa não abre nem fecha o valor.
            (
                "don't: curl -u 'ana:hunter' x",
                "don't: curl -u <segredo> x",
            ),
            ("curl -u ana:hun'ter x' y", "curl -u <segredo> y"),
            // Valor na linha seguinte.
            ("curl -u \\\n  ana:hunter x", "curl -u \\\n  <segredo> x"),
            (
                r#"{"cmd":"curl -u \\\n  ana:hunter x"}"#,
                r#"{"cmd":"curl -u \\\n  <segredo> x"}"#,
            ),
            (
                "use curl -u\nhttps://exemplo.com/x e siga",
                "use curl -u\nhttps://exemplo.com/x e siga",
            ),
            (
                r#"tela de 27" e curl -u "ana:hunter" x"#,
                r#"tela de 27" e curl -u <segredo> x"#,
            ),
        ] {
            assert_eq!(mascarar_curl(texto), esperado);
        }
        for (texto, esperado) in [
            (
                r#"{"cmd":"mysql -phunter","user":"ana"}"#,
                r#"{"cmd":"mysql -p<segredo>","user":"ana"}"#,
            ),
            (r#"["mysql -phunter","x"]"#, r#"["mysql -p<segredo>","x"]"#),
            (
                r#"{"cmd":"mysql -p'duas palavras'","user":"ana"}"#,
                r#"{"cmd":"mysql -p<segredo>","user":"ana"}"#,
            ),
            (
                r#"{"cmd":"mysql -p\"duas palavras\" x","user":"ana"}"#,
                r#"{"cmd":"mysql -p<segredo> x","user":"ana"}"#,
            ),
            // JSON dentro de JSON.
            (
                r#"{"a":"{\"cmd\":\"mysql -phunter\",\"user\":\"ana\"}"}"#,
                r#"{"a":"{\"cmd\":\"mysql -p<segredo>\",\"user\":\"ana\"}"}"#,
            ),
            // Barra no fim do valor anterior não desloca a leitura das aspas.
            (
                r#"{"dir":"C:\\","cmd":"mysql -phunter","user":"ana"}"#,
                r#"{"dir":"C:\\","cmd":"mysql -p<segredo>","user":"ana"}"#,
            ),
            // Sem valor depois do `-p`, nada a trocar.
            (
                r#"{"cmd":"mysql -u root -p","user":"ana"}"#,
                r#"{"cmd":"mysql -u root -p","user":"ana"}"#,
            ),
            (
                "sh -c \"mysql -phunter\"; ls",
                "sh -c \"mysql -p<segredo>\"; ls",
            ),
            // Comando citado na prosa: a frase continua, e o JSON também.
            (
                "Rode \"mysql -phunter\". Depois reinicie",
                "Rode \"mysql -p<segredo>\". Depois reinicie",
            ),
            (
                "\"mysql -phunter\"... falhou",
                "\"mysql -p<segredo>\"... falhou",
            ),
            ("\"mysql -phunter\"? Sim", "\"mysql -p<segredo>\"? Sim"),
            (
                "**\"mysql -phunter\"** falhou",
                "**\"mysql -p<segredo>\"** falhou",
            ),
            (
                "**\"mysql -phunter\"**, falhou",
                "**\"mysql -p<segredo>\"**, falhou",
            ),
            (
                "\"mysql -phunter\"—falhou de novo",
                "\"mysql -p<segredo>\"—falhou de novo",
            ),
            (
                "sh -c 'mysql -phunter'>saida 2>&1",
                "sh -c 'mysql -p<segredo>'>saida 2>&1",
            ),
            (
                r#"{"cmd":"Rode \"mysql -phunter\". Depois reinicie","user":"ana"}"#,
                r#"{"cmd":"Rode \"mysql -p<segredo>\". Depois reinicie","user":"ana"}"#,
            ),
            (
                r#"{"cmd":"mysql -phunter's x","user":"ana"}"#,
                r#"{"cmd":"mysql -p<segredo>","user":"ana"}"#,
            ),
            // Aspa que não fecha: o texto do JSON termina na aspa dele.
            (
                r#"{"cmd":"mysql -p\"hunter x","user":"ana"}"#,
                r#"{"cmd":"mysql -p<segredo>","user":"ana"}"#,
            ),
            // Aspas no meio da senha, com o que o shell só aceita entre elas.
            ("mysql -phun\"ter;,x y\" loja", "mysql -p<segredo> loja"),
            ("mysql -phun'ter' loja", "mysql -p<segredo> loja"),
            ("mysql -phun\\ ter loja", "mysql -p<segredo> loja"),
            ("don't: mysql -p'hunter' x", "don't: mysql -p<segredo> x"),
            ("don't: mysql -p'&hunter' x", "don't: mysql -p<segredo> x"),
            // Aspa solta no fim de uma palavra não abre um texto.
            (
                r#"tela de 27" e mysql -p";hunter" h"#,
                r#"tela de 27" e mysql -p<segredo> h"#,
            ),
            (r#"a" mysql -phun";ter" h"#, r#"a" mysql -p<segredo> h"#),
            ("mysql -pab -phunter x", "mysql -p<segredo> -p<segredo> x"),
            ("mysql \"-phun\"ter x", "mysql \"-p<segredo> x"),
        ] {
            assert_eq!(mascarar_mysql(texto), esperado);
        }
    }

    #[test]
    fn sshpass_e_redis_perdem_so_a_senha() {
        for (texto, esperado) in [
            (
                "sshpass -p hunter ssh -p 22 x",
                "sshpass -p <segredo> ssh -p 22 x",
            ),
            (
                r#"{"cmd":"sshpass -p hunter","user":"ana"}"#,
                r#"{"cmd":"sshpass -p <segredo>","user":"ana"}"#,
            ),
            ("sshpass -p\nls", "sshpass -p\nls"),
            (
                "use sshpass -p para passar a senha",
                "use sshpass -p para passar a senha",
            ),
            (
                "sshpass -p ou -e, nunca os dois",
                "sshpass -p ou -e, nunca os dois",
            ),
            // Seguida do programa, no fim ou junto da opção, a mesma palavra é a senha.
            ("sshpass -p para ssh x", "sshpass -p <segredo> ssh x"),
            (
                "sshpass -p para /usr/bin/scp a x:",
                "sshpass -p <segredo> /usr/bin/scp a x:",
            ),
            ("sshpass -p para", "sshpass -p <segredo>"),
            (
                r#"{"cmd":"sshpass -p para","user":"ana"}"#,
                r#"{"cmd":"sshpass -p <segredo>","user":"ana"}"#,
            ),
            ("sshpass -p para\nls", "sshpass -p <segredo>\nls"),
            (
                "sshpass -ppara passar a senha",
                "sshpass -p<segredo> passar a senha",
            ),
        ] {
            assert_eq!(mascarar_sshpass(texto), esperado);
        }
        assert_eq!(
            mascarar_redis("redis-cli -a 'x y' ping"),
            "redis-cli -a <segredo> ping"
        );
    }

    /// Entradas de 2 MB terminam logo e saem todas mascaradas. O prazo é folgado para a compilação
    /// sem otimização; com custo quadrático, seriam horas.
    #[test]
    fn volume_grande_termina_no_prazo() {
        const TAMANHO: usize = 2 * 1024 * 1024;
        let repetido = |inicio: &str, parte: &str| {
            let vezes = TAMANHO / parte.len();
            (format!("{inicio}{}", parte.repeat(vezes)), vezes)
        };
        type Funcao = fn(&str) -> String;
        let casos: [(Funcao, &str, &str, usize); 12] = [
            (mascarar_curl, "curl ", "-u a:hunter ", 1),
            (mascarar_curl, "", "curl -u a:hunter ", 1),
            (mascarar_curl, "", "curl \"-ua:hunter\"\n", 1),
            (mascarar_curl, "", "curl x\n", 0),
            (mascarar_curl, "curl ", "-u 'a -U \"b ", 0),
            (mascarar_mysql, "mysql ", "-phunter ", 1),
            (mascarar_mysql, "", "mysql \"-phunter\" ", 1),
            (mascarar_mysql, "", "{\"c\":\"mysql -phunter\"},", 1),
            (mascarar_mysql, "", "mysql mariadb ", 0),
            (mascarar_sshpass, "", "sshpass -p hunter ", 1),
            (mascarar_sshpass, "", "sshpass -p para x ", 0),
            (mascarar_redis, "redis-cli ", "-a hunter ", 1),
        ];
        let inicio = Instant::now();
        for (funcao, comeco, parte, trocas) in casos {
            let (texto, vezes) = repetido(comeco, parte);
            let m = funcao(&texto);
            assert!(!m.contains("hunter"), "{parte}");
            assert_eq!(m.matches(TROCA).count(), vezes * trocas, "{parte}");
        }
        // Aspas que cruzam o fim do texto de fora: a leitura adiante não pode se repetir.
        let (texto, _) = repetido("\"mysql ", "-p'a\", -p\\\"b\", ");
        assert!(mascarar_mysql(&texto).contains(TROCA));
        let passou = inicio.elapsed();
        assert!(passou < Duration::from_secs(60), "{passou:?}");
    }
}
