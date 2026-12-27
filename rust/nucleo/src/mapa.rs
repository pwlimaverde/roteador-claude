//! Esqueleto de um arquivo de código: declarações e o intervalo de linhas de cada uma, para ler só
//! o trecho necessário. Heurístico, sem gramática: na dúvida, a declaração some do mapa, nunca o
//! código.

use regex::Regex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Linguagem {
    Rust,
    Python,
    Dart,
    TypeScript,
}

impl Linguagem {
    pub fn da_extensao(ext: &str) -> Option<Self> {
        Some(match ext.to_ascii_lowercase().as_str() {
            "rs" => Self::Rust,
            "py" | "pyi" => Self::Python,
            "dart" => Self::Dart,
            "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => Self::TypeScript,
            _ => return None,
        })
    }

    /// Declarações reconhecidas no começo da linha.
    fn declaracoes(self) -> &'static str {
        match self {
            Self::Rust => {
                r"^(?:pub(?:\([^)]*\))?\s+)?(?:(?:default|const|async|unsafe)\s+|extern\s*(?:\x22\s*\x22\s*)?)*(?:fn|struct|enum|trait|union|type|mod|impl|static|const|macro_rules!)(?:\b|\s|<)"
            }
            Self::Python => r"^(?:async\s+def|def|class)\s+\w",
            Self::Dart => {
                r"^(?:(?:abstract|sealed|base|final|interface|mixin)\s+)*(?:class|mixin|enum|extension|typedef)\s+\w"
            }
            Self::TypeScript => {
                r"^(?:export\s+)?(?:default\s+)?(?:declare\s+)?(?:abstract\s+)?(?:(?:async\s+)?function\b|(?:class|interface|enum|namespace)\s+\w|type\s+\w+[^=]*=|(?:const|let|var)\s+\w+[^=]*=\s*(?:async\s*)?(?:function\b|\([^)]*\)[^=]*=>|\w+\s*=>|\($))"
            }
        }
    }

    /// Função ou método sem palavra-chave (`tipo nome(...) {`), em Dart e TypeScript.
    fn metodo(self) -> Option<&'static str> {
        match self {
            Self::Dart => Some(
                r"^(?:(?:static|external|factory|const|late|final|abstract)\s+)*(?:[\w<>?,.\[\]]+\s+)*(?:(?:get|set|operator)\s+)?[\w.=\[\]<>+*/-]+\s*(?:<[^>]*>)?\s*(?:\(|=>|\{)",
            ),
            Self::TypeScript => Some(
                r"^(?:(?:public|private|protected|static|async|override|readonly|abstract|get|set)\s+|\*\s*)*[#\w$]+\s*(?:<[^>]*>)?\s*\(",
            ),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub linha: usize,
    pub fim: usize,
    pub nivel: usize,
    pub texto: String,
}

/// Palavras que abrem bloco ou chamada, e não declaram nada.
const COMANDOS: [&str; 17] = [
    "if", "for", "while", "switch", "catch", "return", "else", "do", "try", "await", "throw",
    "new", "super", "assert", "yield", "case", "with",
];

/// Troca comentários e o conteúdo de textos por espaços, mantendo as linhas.
fn limpar(codigo: &str, l: Linguagem) -> String {
    let c: Vec<char> = codigo.chars().collect();
    let em = |i: usize, t: &str| t.chars().enumerate().all(|(k, x)| c.get(i + k) == Some(&x));
    let mut saida = String::with_capacity(codigo.len());
    let apagar = |saida: &mut String, x: char| saida.push(if x == '\n' { '\n' } else { ' ' });
    let mut i = 0;
    while i < c.len() {
        let x = c[i];
        let linha = if l == Linguagem::Python {
            x == '#'
        } else {
            em(i, "//")
        };
        if linha {
            while i < c.len() && c[i] != '\n' {
                saida.push(' ');
                i += 1;
            }
            continue;
        }
        if l != Linguagem::Python && em(i, "/*") {
            let mut fundo = 0;
            while i < c.len() {
                if em(i, "/*") && (fundo == 0 || l != Linguagem::TypeScript) {
                    fundo += 1;
                    saida.push_str("  ");
                    i += 2;
                } else if em(i, "*/") {
                    fundo -= 1;
                    saida.push_str("  ");
                    i += 2;
                    if fundo == 0 {
                        break;
                    }
                } else {
                    apagar(&mut saida, c[i]);
                    i += 1;
                }
            }
            continue;
        }
        // Texto cru do Rust: r"…", r#"…"#.
        if l == Linguagem::Rust
            && x == 'r'
            && !(i > 0 && (c[i - 1].is_alphanumeric() || c[i - 1] == '_') && c[i - 1] != 'b')
        {
            let cercas = c[i + 1..].iter().take_while(|y| **y == '#').count();
            if c.get(i + 1 + cercas) == Some(&'"') {
                let fecho = format!("\"{}", "#".repeat(cercas));
                saida.push_str(&" ".repeat(cercas + 2));
                i += cercas + 2;
                while i < c.len() && !em(i, &fecho) {
                    apagar(&mut saida, c[i]);
                    i += 1;
                }
                let resto = (cercas + 1).min(c.len() - i);
                saida.push_str(&" ".repeat(resto));
                i += resto;
                continue;
            }
        }
        // `'a` do Rust é tempo de vida; `'x'` e `'\n'` são caracteres.
        let aspas = match x {
            '"' => true,
            '\'' if l == Linguagem::Rust => {
                c.get(i + 1) == Some(&'\\') || c.get(i + 2) == Some(&'\'')
            }
            '\'' => true,
            '`' => l == Linguagem::TypeScript,
            _ => false,
        };
        if !aspas {
            saida.push(x);
            i += 1;
            continue;
        }
        let triplo: String = [x; 3].iter().collect();
        let fecho = if matches!(l, Linguagem::Python | Linguagem::Dart) && em(i, &triplo) {
            triplo
        } else {
            x.to_string()
        };
        let varias_linhas = fecho.len() == 3 || x == '`' || l == Linguagem::Rust;
        let n = fecho.chars().count();
        saida.push_str(&fecho);
        i += n;
        while i < c.len() && !em(i, &fecho) {
            if c[i] == '\n' && !varias_linhas {
                break;
            }
            if c[i] == '\\' && i + 1 < c.len() {
                saida.push(' ');
                i += 1;
            }
            apagar(&mut saida, c[i]);
            i += 1;
        }
        if em(i, &fecho) {
            saida.push_str(&fecho);
            i += n;
        }
    }
    saida
}

/// Linha (a partir de 1) em que a declaração termina: no `}` do primeiro bloco ou no `;`. O segundo
/// valor diz se há bloco.
fn fim_por_chaves(linhas: &[&str], inicio: usize) -> (usize, bool) {
    let (mut chaves, mut parenteses, mut abriu) = (0i32, 0i32, false);
    for (n, linha) in linhas.iter().enumerate().skip(inicio) {
        for x in linha.chars() {
            match x {
                '(' | '[' => parenteses += 1,
                ')' | ']' => parenteses -= 1,
                // Parâmetros nomeados do Dart e objetos ficam dentro de parênteses.
                '{' if parenteses <= 0 => {
                    chaves += 1;
                    abriu = true;
                }
                '}' if parenteses <= 0 => {
                    chaves -= 1;
                    if chaves <= 0 {
                        return (n + 1, abriu);
                    }
                }
                ';' if chaves == 0 && parenteses <= 0 => return (n + 1, false),
                _ => {}
            }
        }
    }
    (linhas.len(), abriu)
}

fn recuo(linha: &str) -> usize {
    linha.chars().take_while(|c| c.is_whitespace()).count()
}

fn fim_por_recuo(linhas: &[&str], inicio: usize) -> usize {
    let base = recuo(linhas[inicio]);
    let mut parenteses = 0i32;
    let mut fim = inicio;
    let mut cabecalho = true;
    for (n, linha) in linhas.iter().enumerate().skip(inicio) {
        if !linha.trim().is_empty() {
            if !cabecalho && parenteses <= 0 && recuo(linha) <= base {
                break;
            }
            fim = n;
        }
        parenteses += linha.chars().fold(0, |s, x| match x {
            '(' | '[' | '{' => s + 1,
            ')' | ']' | '}' => s - 1,
            _ => s,
        });
        cabecalho &= parenteses > 0;
    }
    fim + 1
}

/// Só as declarações: o corpo das funções não entra.
pub fn esqueleto(codigo: &str, l: Linguagem) -> Vec<Item> {
    let limpo = limpar(codigo, l);
    let linhas: Vec<&str> = limpo.lines().collect();
    let originais: Vec<&str> = codigo.lines().collect();
    let (Ok(declara), Ok(abre_tipo), metodo) = (
        Regex::new(l.declaracoes()),
        Regex::new(r"\b(?:impl|trait|mod|class|mixin|extension|interface|namespace|enum)\b"),
        l.metodo().and_then(|m| Regex::new(m).ok()),
    ) else {
        return Vec::new();
    };
    // Dentro de quais recipientes estamos: (linha do fim, profundidade).
    let mut dentro: Vec<usize> = Vec::new();
    let mut itens = Vec::new();
    let mut n = 0;
    while n < linhas.len() {
        while dentro.last().is_some_and(|fim| n + 1 > *fim) {
            dentro.pop();
        }
        let t = linhas[n].trim();
        let palavra = t
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .next()
            .unwrap_or("");
        let por_nome = declara.is_match(t);
        let em_tipo = !dentro.is_empty() || l == Linguagem::Dart;
        let por_forma = !por_nome
            && em_tipo
            && !COMANDOS.contains(&palavra)
            && metodo.as_ref().is_some_and(|m| m.is_match(t));
        if !por_nome && !por_forma {
            n += 1;
            continue;
        }
        let (fim, bloco) = if l == Linguagem::Python {
            (fim_por_recuo(&linhas, n), true)
        } else {
            fim_por_chaves(&linhas, n)
        };
        let texto = originais.get(n).map_or("", |o| o.trim());
        let texto = texto.trim_end_matches(['{', ':']).trim_end();
        itens.push(Item {
            linha: n + 1,
            fim: fim.max(n + 1),
            nivel: dentro.len(),
            texto: crate::texto::cortar(texto, 160),
        });
        let recipiente =
            bloco && por_nome && abre_tipo.is_match(t.split(['(', '=']).next().unwrap_or(""));
        if recipiente {
            dentro.push(fim);
            n += 1;
        } else {
            n = fim.max(n + 1);
        }
    }
    itens
}

#[cfg(test)]
mod testes {
    use super::*;

    fn mapa(codigo: &str, l: Linguagem) -> Vec<(usize, usize, usize, String)> {
        esqueleto(codigo, l)
            .into_iter()
            .map(|i| (i.linha, i.fim, i.nivel, i.texto))
            .collect()
    }

    fn item(l: usize, f: usize, n: usize, t: &str) -> (usize, usize, usize, String) {
        (l, f, n, t.to_string())
    }

    #[test]
    fn rust_ignora_textos_comentarios_e_corpo() {
        let codigo = "// fn falsa() {\npub struct A<'a> {\n    x: &'a str,\n}\nimpl<'a> A<'a> {\n    pub fn b(&self) -> char {\n        let t = r#\"} fn dentro() {\"#;\n        '{'\n    }\n}\npub const N: u8 = 1;\n/* fn c() { /* } */ */\nfn fim() {}\n";
        assert_eq!(
            mapa(codigo, Linguagem::Rust),
            [
                item(2, 4, 0, "pub struct A<'a>"),
                item(5, 10, 0, "impl<'a> A<'a>"),
                item(6, 9, 1, "pub fn b(&self) -> char"),
                item(11, 11, 0, "pub const N: u8 = 1;"),
                item(13, 13, 0, "fn fim() {}"),
            ]
        );
    }

    #[test]
    fn python_usa_o_recuo() {
        let codigo = "class A:\n    \"\"\"def falso():\n    x\"\"\"\n    def b(\n        self,\n    ):\n        return 1\n\n    async def c(self): pass\n\ndef d():\n    # def e():\n    pass\n";
        assert_eq!(
            mapa(codigo, Linguagem::Python),
            [
                item(1, 9, 0, "class A"),
                item(4, 7, 1, "def b("),
                item(9, 9, 1, "async def c(self): pass"),
                item(11, 13, 0, "def d()"),
            ]
        );
    }

    #[test]
    fn dart_com_parametros_nomeados_e_getter() {
        let codigo = "abstract class A extends B {\n  A({required this.x});\n  int get y => 1;\n  Future<void> z({int a = 1}) async {\n    if (a > 0) {\n      f();\n    }\n  }\n}\nvoid main() {\n  g();\n}\n";
        assert_eq!(
            mapa(codigo, Linguagem::Dart),
            [
                item(1, 9, 0, "abstract class A extends B"),
                item(2, 2, 1, "A({required this.x});"),
                item(3, 3, 1, "int get y => 1;"),
                item(4, 8, 1, "Future<void> z({int a = 1}) async"),
                item(10, 12, 0, "void main()"),
            ]
        );
    }

    #[test]
    fn typescript_com_metodo_e_funcao_de_seta() {
        let codigo = "export interface I {\n  a: string;\n}\nexport class C {\n  private async m(x: number): Promise<void> {\n    if (x) { g(); }\n  }\n}\nexport const f = (a: string) => {\n  return `}${a}`;\n};\nfunction h() {}\n";
        assert_eq!(
            mapa(codigo, Linguagem::TypeScript),
            [
                item(1, 3, 0, "export interface I"),
                item(4, 8, 0, "export class C"),
                item(5, 7, 1, "private async m(x: number): Promise<void>"),
                item(9, 11, 0, "export const f = (a: string) =>"),
                item(12, 12, 0, "function h() {}"),
            ]
        );
    }

    #[test]
    fn codigo_incompleto_nao_derruba() {
        for codigo in ["fn a( {", "\"", "/*", "r#\"", "'", "}", "impl X {\nfn"] {
            for l in [
                Linguagem::Rust,
                Linguagem::Python,
                Linguagem::Dart,
                Linguagem::TypeScript,
            ] {
                esqueleto(codigo, l);
            }
        }
    }
}
