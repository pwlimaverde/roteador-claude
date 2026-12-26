//! Regras de segredo, aplicadas em ordem.

use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

/// Padrões, em ordem, com o texto de troca.
const FONTES: [(&str, &str); 9] = [
    (r"-----BEGIN[\s\S]*?-----END[^-]*-----", "<chave-pem>"),
    (
        r"(?i)\b(?:postgres(?:ql)?|redis|rediss|mysql|mongodb(?:\+srv)?|amqp)://\S+",
        "<url-banco>",
    ),
    (
        r"(?i)\bhttps?://[^\s/@]+:[^\s/@]+@\S+",
        "<url-com-credencial>",
    ),
    (
        r"\b(?:sk-|ghp_|gho_|ghs_|github_pat_|xox[abp]-|AKIA)[A-Za-z0-9_\-]{10,}",
        "<token>",
    ),
    // Só `chave=valor`/`chave: valor`, com prefixo (`DB_PASSWORD=`) ou em JSON (`"senha": "x"`): "trocar a senha do usuário" fica intacto.
    (
        r#"(?i)\b([\w-]*(?:api[_-]?key|token|secret|senha|password|passwd))["'\\]{0,4}\s*[:=]\s*\S+"#,
        "${1}=<segredo>",
    ),
    (r"(?i)\bbearer\s+\S+", "Bearer <segredo>"),
    (r"\b[\w.+-]+@[\w-]+(?:\.[\w-]+)+\b", "<usuario@host>"),
    (r"\b\d{1,3}(?:\.\d{1,3}){3}(?::\d+)?\b", "<ip>"),
    (r"\b[A-Za-z0-9_\-]{40,}\b", "<valor-longo>"),
];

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

/// Condição necessária (barata) para o padrão `i` casar em `texto`.
///
/// Compilar os nove regexes, com `\w`, `\b` e `\d` Unicode, custa cerca de 7 ms por
/// processo, mais que o resto do gancho; só se compila o padrão que pode casar. Cada
/// teste é uma consequência direta do padrão, então o resultado não muda.
fn pode_casar(i: usize, texto: &str) -> bool {
    match i {
        0 => texto.contains("-----BEGIN"),
        1 | 2 => texto.contains("://"),
        3 => ["sk-", "ghp_", "gho_", "ghs_", "github_pat_", "xox", "AKIA"]
            .iter()
            .any(|p| texto.contains(p)),
        4 => texto.contains([':', '=']),
        // `(?i)` com dobra Unicode: só letras ASCII aqui, sem formas especiais.
        5 => texto.to_lowercase().contains("bearer"),
        6 => texto.contains('@'),
        7 => texto.matches('.').count() >= 3,
        8 => maior_corrida_ascii(texto) >= 40,
        _ => true,
    }
}

fn padrao(i: usize) -> Option<&'static Regex> {
    static PADROES: [OnceLock<Option<Regex>>; 9] = [const { OnceLock::new() }; 9];
    // Padrões fixos e testados: uma falha aqui é erro de programação, não de entrada.
    PADROES
        .get(i)?
        .get_or_init(|| Regex::new(FONTES[i].0).ok())
        .as_ref()
}

/// Chave de JSON cujo valor é segredo, seja qual for o formato dele.
fn chave_secreta(chave: &str) -> bool {
    let c = chave.to_lowercase().replace('-', "_");
    [
        "api_key",
        "apikey",
        "token",
        "secret",
        "senha",
        "password",
        "passwd",
        "authorization",
    ]
    .iter()
    .any(|s| c.ends_with(s))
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
    let mut saida = texto.to_string();
    for (i, (_, troca)) in FONTES.iter().enumerate() {
        if !pode_casar(i, &saida) {
            continue;
        }
        if let Some(re) = padrao(i) {
            saida = re.replace_all(&saida, *troca).into_owned();
        }
    }
    saida
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn todos_os_padroes_compilam() {
        assert!((0..FONTES.len()).all(|i| padrao(i).is_some()));
    }

    /// O filtro barato não muda o resultado: compara com todos os padrões aplicados sempre.
    #[test]
    fn filtro_nao_muda_o_resultado() {
        let sem_filtro = |texto: &str| {
            let mut saida = texto.to_string();
            for (i, (_, troca)) in FONTES.iter().enumerate() {
                if let Some(re) = padrao(i) {
                    saida = re.replace_all(&saida, *troca).into_owned();
                }
            }
            saida
        };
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
        for caso in casos {
            assert_eq!(mascarar(caso), sem_filtro(caso), "{caso}");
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
}
