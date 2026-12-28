//! Regras de segredo, aplicadas em ordem.

use crate::comandos::{
    antes_da_aspa_de_fora, fim_da_atribuicao, Abertas, Leituras, COMANDOS, TROCA,
};
use regex::{Captures, Regex};
use serde_json::Value;
use std::sync::OnceLock;

/// Nome de campo que guarda segredo, com sufixo opcional (`SECRET_ACCESS_KEY`, `password_2`).
macro_rules! nome_secreto {
    () => {
        r"[\w-]*(?i-u:api[_-]?key|private[_-]?key|token|secret|segredo|senha|password|passwd|passphrase|[_-]pass|[_-]pwd)(?:[_-]?(?:access|key|base|value|hash|old|new|prod|dev|test|id|\d+))*"
    };
}

/// Valor entre aspas (também com as aspas escapadas de um JSON dentro de texto): vai até a aspa
/// final ou, sem ela, até o fim da linha.
macro_rules! entre_aspas {
    () => {
        r#"(?:\\"(?:[^"\\\n]|\\\\(?:\\.|[^\\"\n])|\\[^"\\\n])*(?:\\")?|"(?:[^"\\\n]|\\.)*"?|'(?:[^'\\\n]|\\.)*'?)"#
    };
}

/// Padrão, texto de troca e condição necessária (barata) para o padrão casar.
///
/// Compilar os regexes, com `\w`, `\b` e `\d` Unicode, custa alguns milissegundos por processo,
/// mais que o resto do gancho; só se compila o padrão que pode casar. Cada condição é uma
/// consequência direta do padrão, então o resultado não muda.
///
/// Os grupos `livre` e `valor` são o trecho sem aspas próprias: ele acaba antes da aspa que fecha o
/// texto de fora, para o JSON continuar válido.
type Regra = (&'static str, &'static str, fn(&str) -> bool);

const REGRAS: [Regra; 16] = [
    (
        r"-----BEGIN[\s\S]*?-----END[^-]*-----",
        "<chave-pem>",
        |t| t.contains("-----BEGIN"),
    ),
    (
        r"(?i)\b(?:postgres(?:ql)?|redis|rediss|mysql|mongodb(?:\+srv)?|amqp)://(?P<livre>\S+)",
        "<url-banco>",
        |t| t.contains("://"),
    ),
    (
        r"(?i)\bhttps?://[^\s/@]+:[^\s/@]+@(?P<livre>\S+)",
        "<url-com-credencial>",
        |t| t.contains("://"),
    ),
    (
        // Depois de `npm_`, só letras e números: `npm_config_registry` é nome de variável. Curto,
        // precisa de um dígito ou maiúscula.
        r"\b(?:(?:sk-|sk_live_|ghp_|gho_|ghs_|ghu_|ghr_|github_pat_|glpat-|xox[abp]-|AKIA|AIza)[A-Za-z0-9_\-]{10,}|npm_[A-Za-z0-9]{10,}|npm_[a-z]*[A-Z0-9][A-Za-z0-9]*)",
        "<token>",
        |t| {
            [
                "sk-",
                "sk_live_",
                "ghp_",
                "gho_",
                "ghs_",
                "ghu_",
                "ghr_",
                "github_pat_",
                "glpat-",
                "xox",
                "AKIA",
                "AIza",
                "npm_",
            ]
            .iter()
            .any(|p| t.contains(p))
        },
    ),
    // JWT: `eyJ` é `{"` em base64. As partes podem ter menos de 40 caracteres;
    // `e30` é o corpo vazio (`{}`).
    (
        r"\beyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{3,}(?:\.[A-Za-z0-9_-]*)?",
        "<token>",
        |t| t.contains("eyJ"),
    ),
    // Cabeçalho com esquema: cobre a credencial seja qual for o formato.
    (
        r#"(?i-u:\b(authorization)["'\\]{0,4}\s*[:=]\s*["'\\]{0,3}(basic|bearer|token)\s+)[^\s"'\\]+"#,
        "${1}: ${2} <segredo>",
        |t| contem(t, &["authorization"]),
    ),
    // `chave=valor` e `chave: valor`, com prefixo (`DB_PASSWORD=`) ou em JSON (`"senha": "x y"`):
    // "trocar a senha do usuário" fica intacto. Valor entre aspas: elas ficam, e o JSON segue válido.
    (
        concat!(
            r"(?i)\b(",
            nome_secreto!(),
            r#"["'\\]{0,4}\s*[:=]\s*)(?:(\\")(?:[^"\\\n]|\\\\(?:\\.|[^\\"\n])|\\[^"\\\n])*(?:\\")?|(")(?:[^"\\\n]|\\.)*"?|(')(?:[^'\\\n]|\\.)*'?)(?P<livre>[^\s,;&|}\])]*)"#
        ),
        "${1}${2}${3}${4}<segredo>${2}${3}${4}",
        |t| t.contains([':', '=']) && tem_nome_secreto(t),
    ),
    // O mesmo, com o valor sem aspas.
    (
        concat!(
            r"(?i)\b(",
            nome_secreto!(),
            r#")["'\\]{0,4}\s*[:=]\s*(?:(?:basic|bearer)\s+)?(?P<livre>(?:[^\s"'\\]|\\[^\s"])\S*)"#
        ),
        "${1}=<segredo>",
        |t| t.contains([':', '=']) && tem_nome_secreto(t),
    ),
    // "senha do admin: X" e "senha admin: X", na mesma linha. O valor pode ser qualquer palavra
    // (veja `PROSA`); `//` é de URL.
    (
        concat!(
            r"(?i)\b((?i-u:senha|password|passwd|passphrase|token|secret|segredo)(?:\s+(?i-u:d[eao]s?|n[ao]s?|em|para|of|for|on|from|to)(?:\s+[\w.@/-]+){1,4}|(?:[ \t]+[^\W\d][\w.@/-]*){1,2})[ \t]*[:=][ \t]*)(?:",
            entre_aspas!(),
            r#"|(?P<valor>[^\s"'/]\S*)|/[^\s/]\S*)"#
        ),
        "${1}<segredo>",
        |t| t.contains([':', '=']) && tem_nome_secreto(t),
    ),
    // `--password valor`; um valor começado por `-` é outra opção. O hífen abre a palavra: o de
    // "refresh-token" ou "feature/reset-password" não é de opção.
    (
        concat!(
            r"(?i)((?:^|[^\w/.-])--?",
            nome_secreto!(),
            r"|--pass)(?:\s+|=)(?:",
            entre_aspas!(),
            r#"|(?P<livre>[^\s"'<-]\S*))"#
        ),
        "${1} <segredo>",
        |t| t.contains('-') && tem_nome_secreto(t),
    ),
    // "a senha é X": o valor precisa de aspas, dígito ou símbolo; "a senha é obrigatória" fica.
    (
        r#"(?i)\b((?i-u:senha|password|passwd|passphrase|token|secret|segredo))((?:\s+[\w-]+){0,4}?\s+(?:é|e\u{301}|eh|is)\s*:?\s+)(?:"[^"\n]+"|'[^'\n]+'|`[^`\n]+`|[^\s"'`<]*(?:\d|[@#$%&*_+=/\\^~]|[!?.:;,-][^\s"'`!?.:;,)])[^\s"'`]*)"#,
        "${1}${2}<segredo>",
        tem_nome_secreto,
    ),
    // `Basic <base64>` solto: um trecho longo com dígito, `=` ou troca de caixa ("Basic auth" fica).
    (
        r"(?-u:\b([Bb]asic|BASIC)\s+[A-Za-z0-9+/]*(?:[a-z][A-Z]|[0-9=])[A-Za-z0-9+/=_-]{6,})",
        "${1} <segredo>",
        |t| contem(t, &["basic"]),
    ),
    // `(?i)` com dobra Unicode: só letras ASCII aqui, sem formas especiais.
    (r"(?i)\bbearer\s+(?P<livre>\S+)", "Bearer <segredo>", |t| {
        contem(t, &["bearer"])
    }),
    (r"\b[\w.+-]+@[\w-]+(?:\.[\w-]+)+\b", "<usuario@host>", |t| {
        t.contains('@')
    }),
    (r"\b\d{1,3}(?:\.\d{1,3}){3}(?::\d+)?\b", "<ip>", |t| {
        t.matches('.').count() >= 3
    }),
    (r"\b[A-Za-z0-9_\-]{40,}\b", "<valor-longo>", |t| {
        maior_corrida_ascii(t) >= 40
    }),
];

/// Regras de `REGRAS` aplicadas antes das senhas de linha de comando: chave PEM, URLs e tokens.
const ANTES_DOS_COMANDOS: usize = 5;

/// Palavras que, depois de "senha do login:" e seguidas de mais texto, começam uma frase ("o botão
/// não funciona", "precisa ser trocada"). Fora da lista, a palavra é tratada como senha.
const PROSA: [&str; 77] = [
    "o", "a", "os", "as", "um", "uma", "e", "é", "eu", "ele", "ela", "isso", "não", "nao", "no",
    "na", "ao", "de", "se", "que", "está", "the", "not", "precisa", "precisam", "deve", "devem",
    "deveria", "pode", "podem", "foi", "era", "será", "sera", "vai", "tem", "fica", "ficou",
    "esta", "estava", "estão", "já", "ja", "ainda", "só", "nunca", "sempre", "sem", "com", "para",
    "por", "quando", "como", "onde", "qual", "use", "usar", "usa", "veja", "ver", "trocar",
    "troque", "expira", "expirou", "falta", "it", "is", "must", "should", "needs", "can", "will",
    "was", "has", "see", "when", "if",
];

/// Trecho do texto a trocar.
struct Troca {
    de: usize,
    ate: usize,
    por: String,
}

/// Unidades que, depois de um número, fazem dele uma medida: "token de atualização: 256 bits".
const UNIDADES: [&str; 27] = [
    "bit",
    "bits",
    "byte",
    "bytes",
    "kb",
    "mb",
    "gb",
    "kib",
    "mib",
    "ms",
    "segundo",
    "segundos",
    "minuto",
    "minutos",
    "hora",
    "horas",
    "dia",
    "dias",
    "caractere",
    "caracteres",
    "dígitos",
    "chars",
    "characters",
    "seconds",
    "minutes",
    "hours",
    "days",
];

/// `numero` seguido, na mesma linha, de uma unidade de medida?
fn medida(numero: &str, resto: &str) -> bool {
    let unidade = resto
        .trim_start_matches([' ', '\t'])
        .split(|c: char| !c.is_alphabetic())
        .next()
        .unwrap_or_default();
    numero.len() <= 6
        && numero.bytes().all(|b| b.is_ascii_digit())
        && UNIDADES.contains(&unidade.to_lowercase().as_str())
}

/// Onde começa o valor, se `trecho` é uma atribuição do shell (`NOME=valor`) com aspa ou escape.
fn valor_da_atribuicao(trecho: &str) -> Option<usize> {
    let (nome, valor) = trecho.split_once('=')?;
    let de_nome = |c: char| c.is_ascii_alphanumeric() || c == '_';
    (!nome.is_empty() && nome.chars().all(de_nome) && valor.contains(['\\', '"', '\'']))
        .then_some(nome.len() + 1)
}

/// Fim do casamento, encurtado se a aspa que fecha o texto de fora vier antes.
fn fim_da_troca(c: &Captures, texto: &str, abertas: &mut Abertas) -> usize {
    match c.name("livre").or_else(|| c.name("valor")) {
        Some(l) => antes_da_aspa_de_fora(texto, l.start(), l.end(), abertas),
        None => c.get(0).map_or(0, |t| t.end()),
    }
}

/// O próximo casamento a partir de `pos` e o fim dele. Até `lido`, onde um casamento anterior já
/// chegou, a busca é por janelas que dobram: num JSON sem espaços cada casamento vai até o fim da
/// linha, e reler tudo a cada um seria quadrático.
fn proximo<'t>(
    re: &Regex,
    texto: &'t str,
    pos: usize,
    lido: usize,
    abertas: &mut Abertas,
) -> Option<(Captures<'t>, usize)> {
    let mut janela = 512;
    let mut limite = if pos < lido {
        pos.saturating_add(janela)
    } else {
        texto.len()
    };
    while limite < texto.len() {
        while !texto.is_char_boundary(limite) {
            limite += 1;
        }
        // Só vale o que acaba antes do limite; o resto do texto poderia alongar o que chega a ele.
        if let Some(c) = re.captures_at(texto.get(..limite)?, pos) {
            let ate = fim_da_troca(&c, texto, abertas);
            if ate < limite {
                return Some((c, ate));
            }
        }
        janela = janela.saturating_mul(2);
        limite = pos.saturating_add(janela);
    }
    let c = re.captures_at(texto, pos)?;
    let ate = fim_da_troca(&c, texto, abertas);
    Some((c, ate))
}

fn trocas(re: &Regex, texto: &str, troca: &str) -> Vec<Troca> {
    let mut abertas = Abertas::default();
    let mut lista: Vec<Troca> = Vec::new();
    let (mut pos, mut lido) = (0, 0);
    while let Some((c, fim)) = proximo(re, texto, pos, lido, &mut abertas) {
        let Some(tudo) = c.get(0).filter(|t| !t.is_empty()) else {
            break;
        };
        // O casamento encurtado pode ter passado por cima do segredo seguinte (`["senha=a","senha=b"]`):
        // a busca continua de onde a troca acaba.
        lido = lido.max(tudo.end());
        pos = fim.max(tudo.start() + 1);
        let prosa = c.name("valor").is_some_and(|v| {
            let palavra = v.as_str().trim_end_matches(['.', ',', ';', '!', '?']);
            // Sozinha, a palavra pode ser a senha.
            PROSA.contains(&palavra.to_lowercase().as_str())
                && texto
                    .get(v.end()..)
                    .unwrap_or_default()
                    .chars()
                    .take_while(|c| *c != '\n')
                    .any(char::is_alphabetic)
        });
        // Só o token tem tamanho e validade; "senha do cofre: 4821 dia 5 muda" é uma senha.
        let de_token = tudo.as_str().to_ascii_lowercase().starts_with("token");
        let medida = de_token
            && c.name("valor")
                .is_some_and(|v| medida(v.as_str(), texto.get(v.end()..).unwrap_or_default()));
        if prosa || medida {
            continue;
        }
        // A palavra do shell pode passar do espaço em que o padrão para.
        let palavra = valor_da_atribuicao(tudo.as_str())
            .and_then(|p| fim_da_atribuicao(texto, tudo.start() + p, &mut abertas));
        let ate = fim.max(palavra.unwrap_or(0));
        // Começou dentro do valor anterior, que foi além do padrão: é parte dele.
        if let Some(anterior) = lista.last_mut().filter(|a| tudo.start() < a.ate) {
            anterior.ate = anterior.ate.max(ate);
            continue;
        }
        let mut por = String::new();
        c.expand(troca, &mut por);
        lista.push(Troca {
            de: tudo.start(),
            ate,
            por,
        });
    }
    lista
}

/// Origem de um byte que veio de uma troca, e não do texto original.
const INSERIDO: usize = usize::MAX;

/// O texto em troca e, se pedido, a posição de cada byte dele no original.
struct Rastro {
    texto: String,
    origem: Option<Vec<usize>>,
}

impl Rastro {
    fn trocar(&mut self, lista: &[Troca]) {
        if lista.is_empty() {
            return;
        }
        let mut texto = String::with_capacity(self.texto.len());
        let mut origem = self.origem.as_ref().map(|o| Vec::with_capacity(o.len()));
        let mut copiado = 0;
        for t in lista {
            texto.push_str(self.texto.get(copiado..t.de).unwrap_or_default());
            texto.push_str(&t.por);
            if let (Some(nova), Some(velha)) = (&mut origem, &self.origem) {
                nova.extend_from_slice(velha.get(copiado..t.de).unwrap_or_default());
                let (antes, depois) = mantidos(
                    self.texto.get(t.de..t.ate).unwrap_or_default().as_bytes(),
                    &t.por,
                );
                nova.extend_from_slice(velha.get(t.de..t.de + antes).unwrap_or_default());
                nova.extend(std::iter::repeat_n(INSERIDO, t.por.len() - antes - depois));
                nova.extend_from_slice(velha.get(t.ate - depois..t.ate).unwrap_or_default());
            }
            copiado = t.ate;
        }
        texto.push_str(self.texto.get(copiado..).unwrap_or_default());
        if let (Some(nova), Some(velha)) = (&mut origem, &self.origem) {
            nova.extend_from_slice(velha.get(copiado..).unwrap_or_default());
        }
        self.texto = texto;
        self.origem = origem;
    }

    /// Tira do texto o que ainda resta dos trechos do original (ordenados e sem sobreposição).
    fn esconder(self, trechos: &[(usize, usize)]) -> String {
        let Some(origem) = self.origem else {
            return self.texto;
        };
        let dentro = |o: usize| {
            let n = trechos.partition_point(|t| t.1 <= o);
            trechos.get(n).is_some_and(|t| t.0 <= o)
        };
        let mut saida = String::with_capacity(self.texto.len());
        // A última coisa escrita foi a marca posta aqui: outra logo depois a repetiria.
        let mut posta = false;
        for (i, c) in self.texto.char_indices() {
            let o = origem.get(i).copied().unwrap_or(INSERIDO);
            if o != INSERIDO && dentro(o) {
                if !saida.ends_with(TROCA) {
                    saida.push_str(TROCA);
                    posta = true;
                }
                continue;
            }
            let repete = posta
                && o == INSERIDO
                && self
                    .texto
                    .get(i..)
                    .is_some_and(|resto| resto.starts_with(TROCA));
            if repete {
                saida.truncate(saida.len() - TROCA.len());
            }
            posta = false;
            saida.push(c);
        }
        saida
    }
}

/// Quantos bytes do começo e do fim de `antes` a troca `por` mantém (o nome do campo, as aspas).
/// A marca (`<segredo>`) nunca conta como mantida.
fn mantidos(antes: &[u8], por: &str) -> (usize, usize) {
    let (abre, fecha) = (
        por.rfind('<').unwrap_or(por.len()),
        por.rfind('>').map_or(0, |f| f + 1),
    );
    let novo = por.as_bytes();
    let iguais = |a: &mut dyn Iterator<Item = (&u8, &u8)>| a.take_while(|(x, y)| x == y).count();
    let comeco = iguais(&mut antes.iter().zip(novo)).min(abre);
    let fim = iguais(&mut antes.iter().rev().zip(novo.iter().rev()));
    let fim = fim
        .min(novo.len() - fecha.max(comeco))
        .min(antes.len() - comeco);
    (comeco, fim)
}

/// Ordena e junta os trechos que se tocam.
fn unir(mut trechos: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    trechos.sort_unstable();
    let mut lista: Vec<(usize, usize)> = Vec::new();
    for (de, ate) in trechos {
        match lista.last_mut().filter(|u| de <= u.1) {
            Some(ultimo) => ultimo.1 = ultimo.1.max(ate),
            None => lista.push((de, ate)),
        }
    }
    lista
}

/// O texto tem algum nome de campo secreto? Os nomes são comparados sem caixa e só em ASCII.
fn tem_nome_secreto(texto: &str) -> bool {
    contem(
        texto,
        &[
            "api", "private", "token", "secret", "segredo", "senha", "pass", "pwd",
        ],
    )
}

fn contem(texto: &str, trechos: &[&str]) -> bool {
    let t = texto.to_ascii_lowercase();
    trechos.iter().any(|x| t.contains(x))
}

/// Maior sequência de `[A-Za-z0-9_-]` no texto.
fn maior_corrida_ascii(texto: &str) -> usize {
    let (mut maior, mut atual) = (0, 0);
    for c in texto.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            atual += 1;
            maior = maior.max(atual);
        } else {
            atual = 0;
        }
    }
    maior
}

fn padrao(i: usize) -> Option<&'static Regex> {
    static PADROES: [OnceLock<Option<Regex>>; REGRAS.len()] =
        [const { OnceLock::new() }; REGRAS.len()];
    // Padrões fixos e testados: uma falha aqui é erro de programação, não de entrada.
    PADROES
        .get(i)?
        .get_or_init(|| Regex::new(REGRAS[i].0).ok())
        .as_ref()
}

/// Chave de JSON cujo valor é segredo, seja qual for o formato dele. Os mesmos nomes do padrão
/// `chave=valor`, com os mesmos sufixos.
fn chave_secreta(chave: &str) -> bool {
    const NOMES: [&str; 14] = [
        "api_key",
        "apikey",
        "private_key",
        "privatekey",
        "token",
        "secret",
        "segredo",
        "senha",
        "password",
        "passwd",
        "passphrase",
        "_pass",
        "_pwd",
        "authorization",
    ];
    const SUFIXOS: [&str; 11] = [
        "access", "key", "base", "value", "hash", "old", "new", "prod", "dev", "test", "id",
    ];
    let c = chave.to_lowercase().replace('-', "_");
    let mut resto = c.as_str();
    loop {
        if NOMES.iter().any(|s| resto.ends_with(s)) {
            return true;
        }
        let curto = resto.trim_end_matches(|x: char| x == '_' || x.is_ascii_digit());
        let curto = SUFIXOS
            .iter()
            .find_map(|s| curto.strip_suffix(s))
            .unwrap_or(curto);
        if curto.len() == resto.len() {
            return false;
        }
        resto = curto;
    }
}

/// `mascarar` em cada texto do JSON; o valor de uma chave de segredo sai inteiro.
pub fn mascarar_json(v: &Value) -> Value {
    match v {
        Value::String(s) => Value::String(mascarar(s)),
        Value::Array(l) => l.iter().map(mascarar_json).collect(),
        Value::Object(m) => m
            .iter()
            .map(|(k, x)| {
                let novo = if chave_secreta(k) && !x.is_null() {
                    Value::String("<segredo>".into())
                } else {
                    mascarar_json(x)
                };
                (k.clone(), novo)
            })
            .collect(),
        outro => outro.clone(),
    }
}

/// Remove o que parece segredo antes de sair da máquina ou ir para o log.
pub fn mascarar(texto: &str) -> String {
    aplicar_regras(texto, true)
}

/// Senhas de linha de comando que a leitura por linha mostraria inteiras ou em parte.
fn senhas_do_shell(texto: &str) -> Vec<(usize, usize)> {
    if !texto.contains(['"', '\'', '\\']) {
        return Vec::new();
    }
    let mut leituras = None;
    let mut lista = Vec::new();
    for c in COMANDOS.iter().filter(|c| contem(texto, c.nomes)) {
        let l = leituras.get_or_insert_with(|| Leituras::novas(texto));
        lista.extend(c.alem_da_linha(l));
    }
    unir(lista)
}

/// Sem o filtro, toda regra é aplicada; o resultado tem de ser o mesmo.
fn aplicar_regras(texto: &str, filtrar: bool) -> String {
    // A leitura do shell só tira do resultado das regras, nunca muda o que elas leem: o que elas
    // escondem continua escondido, mesmo que uma aspa solta estrague essa leitura.
    aplicar_com(texto, filtrar, &senhas_do_shell(texto))
}

fn aplicar_com(texto: &str, filtrar: bool, trechos: &[(usize, usize)]) -> String {
    let mut saida = Rastro {
        texto: texto.to_string(),
        origem: (!trechos.is_empty()).then(|| (0..texto.len()).collect()),
    };
    for (i, (_, troca, pode_casar)) in REGRAS.iter().enumerate() {
        if i == ANTES_DOS_COMANDOS {
            for c in &COMANDOS {
                if filtrar && !contem(&saida.texto, c.nomes) {
                    continue;
                }
                let senhas = c.senhas(&saida.texto).into_iter();
                let lista: Vec<Troca> = senhas
                    .map(|(de, ate)| Troca {
                        de,
                        ate,
                        por: TROCA.to_string(),
                    })
                    .collect();
                saida.trocar(&lista);
            }
        }
        if filtrar && !pode_casar(&saida.texto) {
            continue;
        }
        if let Some(re) = padrao(i) {
            let lista = trocas(re, &saida.texto, troca);
            saida.trocar(&lista);
        }
    }
    saida.esconder(trechos)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn todos_os_padroes_compilam() {
        assert!((0..REGRAS.len()).all(|i| padrao(i).is_some()));
    }

    /// O filtro barato não muda o resultado: compara com todos os padrões aplicados sempre.
    #[test]
    fn filtro_nao_muda_o_resultado() {
        let longo = "a".repeat(45);
        let casos = [
            "texto comum sem nada",
            "-----BEGIN RSA PRIVATE KEY-----\nabc\n-----END RSA PRIVATE KEY-----",
            "REDIS://x:y@h e HTTPS://u:p@host/x",
            "sk-abcdefghijklmn e ghp_0123456789abcdef e xoxb-1234567890ab",
            "Senha: 123 api-key=xyz PASSWORD = q",
            "BEARER abc.def e bearer\tx",
            "ação fulano.da-silva+x@exemplo.com.br",
            "192.168.0.1:8080 e 1.2.3",
            longo.as_str(),
            "token=sk-abcdefghijklmn@x.y.z.w 10.0.0.1",
        ];
        let formatos = FORMATOS.iter().map(|(t, _)| *t);
        let casos = casos.into_iter().chain(formatos).chain(INTACTOS);
        for caso in casos {
            assert_eq!(mascarar(caso), aplicar_regras(caso, false), "{caso}");
        }
    }

    /// (texto, segredo fictício que não pode sobrar).
    const FORMATOS: [(&str, &str); 78] = [
        ("Authorization: Basic dXNlcjpwYXNz", "dXNl"),
        (r#"{"Authorization": "Basic YTpi"}"#, "YTpi"),
        ("curl -H 'authorization: Bearer abc123' x", "abc123"),
        ("usa Basic dXNlcjpwYXNz no header", "dXNl"),
        ("glpat-AbCdEfGhIjKlMnOp", "AbCd"),
        ("chave AIzaSyA0123456789abcdefghijk aqui", "SyA0"),
        ("AWS_SECRET_ACCESS_KEY=ab/cd+ef", "ab/cd"),
        ("SECRET_KEY_BASE: qwe", "qwe"),
        ("export CLIENT_SECRET_2=qwe", "qwe"),
        ("SMTP_PASS=hunter", "hunter"),
        ("mysql --password hunter -h x", "hunter"),
        ("cli --token=hunter x", "hunter"),
        ("cli --token 'minha chave' x", "chave"),
        ("cli --db-password \"minha chave\" x", "chave"),
        ("a senha é hunter2", "hunter2"),
        ("A SENHA É Hunter2.", "Hunter2"),
        ("a senha do banco de dev é h@nter", "h@nter"),
        ("the password is hunter-x", "hunter-x"),
        ("a senha é \"tres palavras soltas\"", "soltas"),
        (r#"{"password": "tres palavras soltas", "a": 1}"#, "soltas"),
        (r#"{"password":"com \" aspa dentro","a":1}"#, "dentro"),
        (r#"{\"senha\": \"tres palavras soltas\"}"#, "soltas"),
        (r#"{\"senha\": \"com \\\" aspa dentro\"}"#, "dentro"),
        ("DB_PASSWORD='tres palavras soltas'", "soltas"),
        ("token: \"sem fim da aspa", "aspa"),
        ("token: Bearer hunter", "hunter"),
        ("senha=\"ab\"cdef", "cdef"),
        ("(--token hunter)", "hunter"),
        ("\"--password hunter\"", "hunter"),
        ("cli --token abc --password hunter", "hunter"),
        ("senha do admin: hunter", "hunter"),
        ("Senha do banco de dev = hunter", "hunter"),
        ("a senha do admin: 'duas palavras'", "palavras"),
        ("password for admin@site: hunter", "hunter"),
        ("curl -u ana:hunter https://x.y", "hunter"),
        ("curl -s -uana:hunter https://x.y", "hunter"),
        ("curl -su ana:hunter https://x.y", "hunter"),
        ("curl --user=ana:hunter https://x.y", "hunter"),
        ("curl -u 'ana:duas palavras' https://x.y", "palavras"),
        ("curl -u ana:\"duas palavras\" https://x.y", "palavras"),
        ("curl https://x.y \\\n  -u ana:hunter", "hunter"),
        ("curl -u ana:abc -U eva:hunter https://x.y", "hunter"),
        (r#"{"cmd": "curl -u \"ana:hunter\" x"}"#, "hunter"),
        ("mysql -phunter -h x", "hunter"),
        ("mysql -u root -phunter loja", "hunter"),
        ("mysqldump -uroot -p'duas palavras' loja", "palavras"),
        ("api_secret_id: hunter", "hunter"),
        ("API_TOKEN_ID=hunter", "hunter"),
        ("npm_AbCdEf0123456789", "AbCd"),
        ("usa eyJhbGciOi.eyJzdWIiOi.c2VuaGE no header", "c2Vu"),
        ("senha=\\hunter", "hunter"),
        ("senha=<hunter", "hunter"),
        ("MYSQL_PWD=hunter mysql loja", "hunter"),
        ("export DB_PWD='duas palavras'", "palavras"),
        ("mysql -u root \"-phunter\" loja", "hunter"),
        ("mysql \"-pduas palavras\" loja", "palavras"),
        ("mariadb '-pduas palavras' loja", "palavras"),
        (r#"{"cmd": "mysql \"-phunter\" loja"}"#, "hunter"),
        ("curl -u ana:abc -u eva:hunter x", "hunter"),
        ("curl -u a:b -u c:d --user eva:hunter x", "hunter"),
        ("curl -U a:b -U eva:hunter x", "hunter"),
        ("senha do admin: hunter funciona", "hunter"),
        ("senha do admin: ossos", "ossos"),
        (r#"{"cmd":"mysql -phunter","user":"ana"}"#, "hunter"),
        ("curl \"-uana:hunter\" x", "hunter"),
        ("curl \"-u\" \"ana:hunter\" x", "hunter"),
        ("senha admin: hunter", "hunter"),
        ("senha admin: Hunter88 no painel", "Hunter88"),
        ("password root = hunter", "hunter"),
        ("senha do admin: precisa", "precisa"),
        ("sshpass -p hunter ssh root@x", "hunter"),
        ("sshpass -phunter ssh root@x", "hunter"),
        ("sshpass -v -p 'duas palavras' ssh x", "palavras"),
        ("/usr/bin/sshpass \"-p\" \"hunter\" ssh x", "hunter"),
        ("redis-cli -h x -a hunter ping", "hunter"),
        ("npm_abc123", "abc123"),
        ("eyJhbGciOiJub25lIn0.e30.abcdefgh12", "abcdefgh12"),
        ("eyJhbGciOiJub25lIn0.e30.", "e30"),
    ];

    const INTACTOS: [&str; 38] = [
        "trocar a senha do usuário",
        "a senha é obrigatória",
        "a senha é obrigatória, e o token é opcional.",
        "max_tokens: 4096",
        "--max-tokens 4096",
        "Basic auth",
        "Basic authentication com JavaScript",
        "basic functionality for TypeScript",
        "cli --token --verbose",
        "o token expira; a sessão é renovada",
        "o refresh-token expirou no login",
        "x-api-key ausente no cabeçalho",
        "git merge feature/reset-password main",
        "trocar a senha do admin",
        "a senha do usuário:\n- expira em 90 dias",
        "o token de acesso https://x.y/z",
        "docker run -u 1000:1000 imagem",
        "curl -u ana https://x.y",
        "mysql -u root -p loja",
        "docker run -p3306:3306 mysql",
        "npm_config_registry",
        "user_id: 7",
        "o mysql parou",
        "trocar a senha do login: o botão não funciona",
        "o token da API: não está no cabeçalho",
        "a senha do usuário no login: a tela trava",
        "OLDPWD=/tmp e PWD=/root",
        "mysql loja -e \"select 1\" \"-p\"",
        "a senha do admin: precisa ser trocada",
        "o token do usuário no endpoint: deveria expirar em 5 minutos",
        "o secret do GitHub: use o environment prod",
        "trocar a senha admin: o botão sumiu",
        "senha\nusuario: ana",
        "o token expira 10:30",
        "npm_lifecycle_event e npm_package_version",
        "sshpass -e ssh -p 2222 x",
        "sshpass -f arq ssh -p 2222 x",
        "redis-cli -h x ping",
    ];

    #[test]
    fn cada_formato_e_mascarado() {
        for (texto, segredo) in FORMATOS {
            let m = mascarar(texto);
            assert!(!m.contains(segredo), "{texto} -> {m}");
            assert!(m.contains('<'), "{texto} -> {m}");
        }
        for texto in INTACTOS {
            assert_eq!(mascarar(texto), texto);
        }
        // O que vem depois do valor entre aspas continua legível.
        assert_eq!(
            mascarar(r#"{"password":"a b","user":"x"}"#),
            r#"{"password":"<segredo>","user":"x"}"#
        );
        // O comando em volta também.
        assert_eq!(
            mascarar("curl -s -u ana:hunter https://x.y"),
            "curl -s -u <segredo> https://x.y"
        );
        assert_eq!(mascarar("mysql -phunter loja"), "mysql -p<segredo> loja");
        assert_eq!(
            mascarar("mysql \"-phunter\" loja"),
            "mysql \"-p<segredo>\" loja"
        );
        assert_eq!(
            mascarar("curl -u ana:hunter -u eva:hunter2 x"),
            "curl -u <segredo> -u <segredo> x"
        );
    }

    /// O segundo segredo de um JSON sem espaços não some dentro do casamento do primeiro.
    #[test]
    fn dois_segredos_em_json_compacto() {
        let formas = [
            "X_PWD=@",
            "export X_PWD=@",
            "senha=@",
            "token: @",
            "postgres://u:@@h/b",
            "https://u:@@h/x",
            "Bearer @",
            "Authorization: Bearer @",
            "senha do admin: @",
            "a senha é @",
            "--password @",
            "sshpass -p @ ssh h",
            "mysql -u ana -p@",
            "curl -u ana:@ h",
        ];
        for a in formas {
            for b in formas {
                let (a, b) = (a.replacen('@', "QZ1", 1), b.replacen('@', "QZ2", 1));
                for texto in [
                    format!(r#"["{a}","{b}"]"#),
                    format!(r#"{{"c":"{a}","d":"{b}"}}"#),
                    format!(r#"[["{a}"],{{"d":"{b}"}}]"#),
                    format!(r#"["{a}","x","{b}","{a}"]"#),
                ] {
                    let saida = mascarar(&texto);
                    assert!(!saida.contains("QZ"), "{texto} -> {saida}");
                    assert!(
                        serde_json::from_str::<Value>(&saida).is_ok(),
                        "{texto} -> {saida}"
                    );
                }
            }
        }
        // Mais longe que a primeira janela de busca, e com letra acentuada no limite dela.
        for n in [500, 511, 512, 513, 5000] {
            let meio = "é".repeat(n);
            let texto = format!(r#"["senha=QZ1","{meio}","senha=QZ2{meio}","senha=QZ3"]"#);
            let saida = mascarar(&texto);
            assert!(!saida.contains("QZ"), "{n}: {saida}");
            assert!(serde_json::from_str::<Value>(&saida).is_ok(), "{n}");
        }
    }

    /// Reler depois de cada corte não pode custar o texto inteiro a cada segredo.
    #[test]
    fn json_compacto_com_muitos_segredos_termina_no_prazo() {
        let texto = format!("[{}\"x\"]", r#""senha=QZ1","#.repeat(20_000));
        let inicio = std::time::Instant::now();
        let saida = mascarar(&texto);
        assert!(!saida.contains("QZ"));
        assert!(serde_json::from_str::<Value>(&saida).is_ok());
        let durou = inicio.elapsed();
        assert!(durou.as_secs() < 20, "{durou:?}");
    }

    /// Número e unidade depois de "senha" são a senha; só o token tem medida.
    #[test]
    fn medida_so_vale_para_token() {
        for nome in [
            "senha",
            "Senha",
            "password",
            "passphrase",
            "segredo",
            "secret",
        ] {
            let saida = mascarar(&format!("{nome} do cofre: 4821 dia 5 muda"));
            assert!(!saida.contains("4821"), "{saida}");
        }
        let intacto = "token de atualização: 256 bits";
        assert_eq!(mascarar(intacto), intacto);
    }

    /// Muitos pares na mesma linha não multiplicam o tempo: o gancho tem prazo.
    #[test]
    fn muitos_pares_terminam_no_prazo() {
        let par = "-u a:hunter ";
        let vezes = 2 * 1024 * 1024 / par.len();
        let inicio = std::time::Instant::now();
        let m = mascarar(&format!("curl {}", par.repeat(vezes)));
        let passou = inicio.elapsed();
        assert!(!m.contains("hunter"));
        assert_eq!(m.matches("<segredo>").count(), vezes);
        assert!(passou.as_secs() < 60, "{passou:?}");
    }

    /// Um JSON com segredos em texto continua sendo JSON, também dentro de outro JSON.
    #[test]
    fn json_mascarado_continua_valido() {
        let dentro = r#"{"password": "x y", "api_secret_id": "a\"b", "user": "ana"}"#;
        let fora = serde_json::json!({ "corpo": dentro }).to_string();
        let mysql = r#"{"cmd":"mysql -phunter loja","password":"x y","user":"ana"}"#;
        let mysql_no_fim = r#"{"password":"x y","cmd":"mysql -phunter","user":"ana"}"#;
        let curl = r#"{"password":"x y","cmd":"curl -u ana:hunter","user":"ana"}"#;
        for texto in [dentro, fora.as_str(), mysql, mysql_no_fim, curl] {
            let m = mascarar(texto);
            let v: Result<Value, _> = serde_json::from_str(&m);
            assert!(v.is_ok(), "{m}");
            assert!(m.contains("ana") && !m.contains("x y"), "{m}");
            assert!(!m.contains("hunter"), "{m}");
        }
    }

    #[test]
    fn chaves_com_sufixo() {
        for k in [
            "AWS_SECRET_ACCESS_KEY",
            "secretAccessKey",
            "client-secret-2",
            "db_pass",
            "MYSQL_PWD",
            "api_secret_id",
            "Authorization",
        ] {
            assert!(chave_secreta(k), "{k}");
        }
        for k in ["max_tokens", "key", "bypass", "user", "user_id", "", "_1"] {
            assert!(!chave_secreta(k), "{k}");
        }
    }

    #[test]
    fn mascara_semantica() {
        for t in [
            r#"{"password": "hunter2"}"#,
            r#"{\"senha\": \"hunter2\"}"#,
            "DB_PASSWORD=hunter2",
        ] {
            assert!(!mascarar(t).contains("hunter2"), "{t}");
        }
        let v = serde_json::json!({"user": "a", "x": [{"access_token": "b c d"}], "cmd": "PGPASSWORD=q ls"});
        let m = mascarar_json(&v).to_string();
        assert!(
            m.contains("\"user\":\"a\"") && !m.contains("b c d") && !m.contains("=q"),
            "{m}"
        );
        assert_eq!(
            mascarar("usa o token=abc123 no header"),
            "usa o token=<segredo> no header"
        );
        assert_eq!(
            mascarar("trocar a senha do usuário"),
            "trocar a senha do usuário"
        );
        assert_eq!(
            mascarar("conecta em postgres://u:s@h:5432/b"),
            "conecta em <url-banco>"
        );
        assert_eq!(
            mascarar("fulano@exemplo.com no 10.0.0.5"),
            "<usuario@host> no <ip>"
        );
        assert_eq!(mascarar("Bearer abcdefghijkl"), "Bearer <segredo>");
    }

    /// Texto comum perto de um comando ou de um nome de segredo: só a senha sai.
    #[test]
    fn texto_comum_fica() {
        for (texto, esperado) in [
            ("mysql -port 3306", "mysql -port 3306"),
            (
                "mysql -port=3306 -pX1 db",
                "mysql -port=3306 -p<segredo> db",
            ),
            (
                "token de atualização: 256 bits",
                "token de atualização: 256 bits",
            ),
            ("mysql -pX1; ssh -p22 h", "mysql -p<segredo>; ssh -p22 h"),
            (
                "mysql -pX1 db && sudo ssh -p22 h",
                "mysql -p<segredo> db && sudo ssh -p22 h",
            ),
            // Continuam escondidos.
            ("mysql -port", "mysql -p<segredo>"),
            ("mysql -port3306 db", "mysql -p<segredo> db"),
            (
                "token de atualização: 256abc",
                "token de atualização: <segredo>",
            ),
            ("senha do cofre: 256", "senha do cofre: <segredo>"),
            (
                "mysql -pX1; mysql -pX2 db",
                "mysql -p<segredo>; mysql -p<segredo> db",
            ),
            (
                "mysql -e \"select 1; select 2\" -pX1",
                "mysql -e \"select 1; select 2\" -p<segredo>",
            ),
            (
                "mysql -pX1; ssh h mysql -pX2",
                "mysql -p<segredo>; ssh h mysql -p<segredo>",
            ),
            ("mysql -pX1;X2 db", "mysql -p<segredo> db"),
            ("mysql -pX1\\; db", "mysql -p<segredo> db"),
        ] {
            assert_eq!(mascarar(texto), esperado, "{texto}");
        }
    }

    /// O valor sem aspas acaba antes da aspa do JSON, em qualquer regra e nível.
    #[test]
    fn json_continua_valido() {
        for texto in [
            r#"{"c":"export MYSQL_PWD=Q1"}"#,
            r#"{"c":"export MYSQL_PWD=Q1","d":1}"#,
            r#"["export MYSQL_PWD=Q1", {"d":1}]"#,
            r#"{"c":"export MYSQL_PWD='Q1'"}"#,
            r#"{"c":"curl -H Authorization: Bearer Q1abcdef"}"#,
            r#"{"c":"ver Bearer Q1abcdef"}"#,
            r#"{"c":"postgres://u:Q1@h/db"}"#,
            r#"{"c":"https://u:Q1@h/db"}"#,
            r#"{"c":"cli --password Q1"}"#,
            r#"{"c":"senha do admin: Q1"}"#,
            r#"{"c":"{\"d\":\"export MYSQL_PWD=Q1\"}"}"#,
            "{\n  \"c\": \"export MYSQL_PWD=Q1\"\n}",
        ] {
            assert!(serde_json::from_str::<Value>(texto).is_ok(), "{texto}");
            let m = mascarar(texto);
            assert!(!m.contains("Q1"), "{texto}\n{m}");
            assert!(serde_json::from_str::<Value>(&m).is_ok(), "{texto}\n{m}");
        }
        // Aspa que não fecha nada é da senha.
        for texto in ["MYSQL_PWD=Q1\"}Q2", "\"MYSQL_PWD=Q1\"Q2 x\""] {
            let m = mascarar(texto);
            assert!(!m.contains("Q1") && !m.contains("Q2"), "{texto}\n{m}");
        }
    }

    /// O valor da atribuição vai até o fim da palavra do shell, com ou sem aspa solta antes.
    #[test]
    fn atribuicao_com_espaco_escapado_ou_aspas_coladas() {
        for antes in ["", "\"", "don't ", "x\" ", "' | "] {
            for valor in ["Z1\\ Z2", "Z1'Z2 Z3'", "\"Z1 Z2\"'Z3 Z4'"] {
                let texto = format!("{antes}export MYSQL_PWD={valor} ls");
                let m = mascarar(&texto);
                assert!(!m.contains('Z'), "{texto}\n{m}");
                assert!(m.ends_with(" ls"), "{texto}\n{m}");
            }
        }
        // Outro nome de segredo dentro do valor não desfaz a troca.
        let m = mascarar("A_PWD=x'Z1 B_PWD=Z2' ls");
        assert!(!m.contains('Z'), "{m}");
        // Aspa que não fecha não leva o resto da linha.
        assert_eq!(
            mascarar("MYSQL_PWD=it's no servidor"),
            "MYSQL_PWD=<segredo> no servidor"
        );
    }

    #[test]
    fn sshpass_com_palavra_de_ligacao_como_senha() {
        for comando in ["mosh x", "ssh x", "outro -v x", "outro ana@h"] {
            let m = mascarar(&format!("sshpass -p com {comando}"));
            assert!(m.starts_with("sshpass -p <segredo>"), "{m}");
        }
        for prosa in [
            "use sshpass -p para passar a senha",
            "sshpass -p com sua senha",
        ] {
            assert_eq!(mascarar(prosa), prosa);
        }
    }

    /// Só as regras, sem a leitura do shell.
    fn so_regras(texto: &str) -> String {
        aplicar_com(texto, true, &[])
    }

    /// `parte` sai de `todo` tirando caracteres, sem pôr nem trocar nenhum?
    fn subsequencia(parte: &str, todo: &str) -> bool {
        let mut resto = todo.chars();
        parte.chars().all(|c| resto.any(|r| r == c))
    }

    /// O que já estava escondido continua assim: a leitura do shell só tira texto.
    fn so_tira(texto: &str) {
        let (regras, tudo) = (so_regras(texto), mascarar(texto));
        let parte = tudo.replace(TROCA, "");
        assert!(
            subsequencia(&parte, &regras.replace(TROCA, "")),
            "{texto}\n{regras}\n{tudo}"
        );
    }

    /// Senhas (`Q1`, `Q2`, `Senha9`, `hunter`) das revisões da leitura de aspas. Nenhuma parte pode
    /// sobrar, e `FICA` não pode sumir.
    #[test]
    fn senha_que_o_shell_le_inteira_sai_inteira() {
        for texto in [
            "git commit -m \"t\n\ncorpo\n\" && mysql -p'Q1\", Q2' db FICA",
            r"mysql -p'Q1'\'' Q2' db FICA",
            "mysql -pQ1\" \"Q2 db FICA",
            r"curl -u 'ana:Q1'\'' Q2' https://h FICA",
            r"sshpass -p 'Q1'\'' Q2' ssh h FICA",
            r"redis-cli -a 'Q1'\'' Q2' ping FICA",
            r"sshpass -p '<Q1 Q2\' ssh h FICA",
            r"sh -c 'mysql -p'\''Q1 Q2'\'' db' FICA",
            r#"ssh h 'sh -c "mysql -p\"Q1 Q2\" db"' FICA"#,
            "5 \" de tela e curl -u ana:'&Senha9\"' h FICA",
            "Monitor de 27\" e curl -u ana:'&Senha9\"' h FICA",
            "5 \" de tela e mysql -p'#Senha9\"' h FICA",
            "mysql -p'ab& hunter\"!cd' h FICA",
            "X=$(curl -s -u 'ana:Senha9' https://h/x); echo 'FICA'",
            "curl -u ana:'Senha9' https://h/x; echo 'FICA'",
            r#"sh -c 'mysql -p'"'"'Q1 Q2'"'"' db' FICA"#,
            r#"sh -c 'curl -u '"'"'ana:Q1 Q2'"'"' h' FICA"#,
            // JSON em texto, com o comando no começo de uma linha dele.
            r#"{"c":"cat <<\"EOF\"\nx\nEOF\nmysql -pQ1 db","u":"FICA"}"#,
            r#"{"c":"echo a\nmysql -p'Q1 Q2' db\nls","u":"FICA"}"#,
            r#"{"c":"ls\nmysql -pQ1\\\"Q2 FICA","u":"x"}"#,
            r#"{"c":"ls\ncurl -u ana:Senha9 https://h","u":"FICA"}"#,
            r#"{"c":"ls\nsshpass -p Senha9 ssh h","u":"FICA"}"#,
            r#"{"c":"ls\nredis-cli -a Senha9 ping","u":"FICA"}"#,
            // Heredoc: a aspa sem par de fora ou de outra linha não muda a leitura do corpo.
            "cat <<\"EOF\"\n{\"c\":\"mysql -p'Q1 Q2' db\",\"u\":\"FICA\"}\nEOF",
            "echo 5\\\" && cat <<'EOF'\ndon't\nmysql -p'Q1\", Q2' db FICA\nEOF",
            "cat <<EOF >a\n{\"password\":\"Q1\"}\nEOF\nmysql -p\"Q1 Q2\" db FICA",
        ] {
            let m = mascarar(texto);
            for parte in ["Q1", "Q2", "Senha9", "hunter"] {
                assert!(!m.contains(parte), "{texto}\n{m}");
            }
            // O que as regras já apagam junto não volta.
            assert_eq!(
                m.contains("FICA"),
                so_regras(texto).contains("FICA"),
                "{texto}\n{m}"
            );
            so_tira(texto);
        }
    }

    /// Prosa com aspas: o resultado das regras não muda.
    #[test]
    fn prosa_com_aspas_fica_como_estava() {
        for texto in [
            "- \"mariadb -h h -p'hunter'\" e A 5\" B",
            "Rode \"mysql -phunter\"e depois corrija",
            "Rode \"mysql -phunter\". Depois, don't reinicie",
            "use \"mysql -p\"*. Depois",
            "curl -u ana https://h e \"outra coisa\"",
            "rode \"mysql -p\" e digite a senha",
            r#"{"c":"ls\ncurl -u ana https://h","u":"x"}"#,
            r#"{"cmd":"mysql -phunter","user":"ana"}"#,
        ] {
            assert_eq!(mascarar(texto), so_regras(texto), "{texto}");
        }
    }

    /// Pedaços sorteados, com e sem sentido: nada que as regras escondem reaparece.
    #[test]
    fn a_leitura_do_shell_so_tira_texto() {
        const PARTES: [&str; 28] = [
            "mysql -p",
            "curl -u ana:",
            "sshpass -p ",
            "redis-cli -a ",
            "Q1",
            "Q2",
            " ",
            " ",
            "'",
            "'",
            "\"",
            "\"",
            "\\\"",
            "\\",
            "'\\''",
            "\n",
            "\\n",
            "don't",
            "é",
            ";",
            "&",
            "senha: ",
            "--password ",
            "<<EOF\n",
            "\nEOF\n",
            "{\"c\":\"",
            "\"}",
            "https://u:p@h/x",
        ];
        let mut semente: u64 = 0x9E37_79B9_7F4A_7C15;
        for _ in 0..20_000 {
            let mut texto = String::new();
            for _ in 0..14 {
                semente ^= semente << 13;
                semente ^= semente >> 7;
                semente ^= semente << 17;
                let n = usize::try_from(semente % PARTES.len() as u64).unwrap_or(0);
                texto.push_str(PARTES[n]);
            }
            so_tira(&texto);
        }
    }

    #[test]
    fn troca_mantem_a_origem_do_que_fica() {
        for (antes, por, esperado) in [
            ("senha=abc", "senha=<segredo>", (6, 0)),
            ("\"x\": \"abc\"", "\"x\": \"<segredo>\"", (6, 1)),
            ("hunto>", "<segredo>", (0, 0)),
            ("<a", "<segredo>", (0, 0)),
        ] {
            assert_eq!(mantidos(antes.as_bytes(), por), esperado, "{antes}");
        }
    }
}
