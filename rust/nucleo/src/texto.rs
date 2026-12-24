//! Operações de texto com a semântica do `str` do Python (contagem por caractere,
//! `strip`, `splitlines` e `\s`), para os textos e cortes saírem iguais nos dois motores.

/// Espaço para o `str.isspace()` e o `\s` do Python (inclui `\x1c`–`\x1f`, que o Rust não conta).
pub fn espaco(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// `str.strip()`.
pub fn strip(s: &str) -> &str {
    s.trim_matches(espaco)
}

/// `str.lstrip()`.
pub fn lstrip(s: &str) -> &str {
    s.trim_start_matches(espaco)
}

/// Quebras de linha do `str.splitlines()`.
fn quebra(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r'
            | '\x0b'
            | '\x0c'
            | '\x1c'
            | '\x1d'
            | '\x1e'
            | '\u{85}'
            | '\u{2028}'
            | '\u{2029}'
    )
}

/// `str.splitlines()` (sem as quebras; `\r\n` conta como uma).
pub fn splitlines(s: &str) -> Vec<&str> {
    let mut linhas = Vec::new();
    let mut inicio = 0;
    let mut iter = s.char_indices().peekable();
    while let Some((i, c)) = iter.next() {
        if quebra(c) {
            linhas.push(&s[inicio..i]);
            let mut fim = i + c.len_utf8();
            if c == '\r' {
                if let Some(&(j, '\n')) = iter.peek() {
                    iter.next();
                    fim = j + 1;
                }
            }
            inicio = fim;
        }
    }
    if inicio < s.len() {
        linhas.push(&s[inicio..]);
    }
    linhas
}

/// `s[:n]` do Python (por caractere, não por byte).
pub fn fatiar(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// `s[-n:]` do Python.
pub fn final_de(s: &str, n: usize) -> &str {
    let total = s.chars().count();
    if total <= n {
        return s;
    }
    match s.char_indices().nth(total - n) {
        Some((i, _)) => &s[i..],
        None => s,
    }
}

/// `len(s)` do Python.
pub fn tamanho(s: &str) -> usize {
    s.chars().count()
}

/// `re.sub(r"\s+", " ", s)`.
pub fn colapsar_espacos(s: &str) -> String {
    let mut saida = String::with_capacity(s.len());
    let mut em_espaco = false;
    for c in s.chars() {
        if espaco(c) {
            if !em_espaco {
                saida.push(' ');
            }
            em_espaco = true;
        } else {
            saida.push(c);
            em_espaco = false;
        }
    }
    saida
}

/// Corta em `limite` caracteres com reticências (`texto[: limite - 1] + "…"`).
pub fn cortar(texto: &str, limite: usize) -> String {
    if tamanho(texto) <= limite {
        return texto.to_string();
    }
    let mut corte = fatiar(texto, limite.saturating_sub(1)).to_string();
    corte.push('…');
    corte
}

/// `texto.split(maxsplit=1)[0]` (primeira palavra; vazio se não houver).
pub fn primeira_palavra(texto: &str) -> &str {
    lstrip(texto).split(espaco).next().unwrap_or("")
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn como_o_python() {
        assert_eq!(splitlines("a\r\nb\nc\r"), vec!["a", "b", "c"]);
        assert_eq!(splitlines("a\n\nb"), vec!["a", "", "b"]);
        assert_eq!(splitlines(""), Vec::<&str>::new());
        assert_eq!(fatiar("ação", 2), "aç");
        assert_eq!(final_de("ação", 2), "ão");
        assert_eq!(colapsar_espacos(" a \n\t b "), " a b ");
        assert_eq!(cortar("abcdef", 4), "abc…");
        assert_eq!(cortar("abc", 4), "abc");
        assert_eq!(strip("\x1c x \n"), "x");
        assert_eq!(primeira_palavra("  roteador status"), "roteador");
    }
}
