//! Leitura do texto inteiro pela gramática do shell: palavras, aspas e escapes.
//!
//! A quebra de linha dentro de aspas é texto comum. O que está entre aspas (`sh -c '...'`, um
//! campo de JSON) é lido de novo, já sem os escapes de fora, até o nível em que está a opção.

/// Níveis de aspas dentro de aspas. Mais fundo que isso não há leitura: a do último nível veria o
/// texto inteiro como uma palavra, relida a cada senha.
const FUNDO: usize = 6;

/// Até onde procurar a aspa que fecha uma senha lida à parte.
const SENHA: usize = 256;

/// Um byte lido e o lugar dele no texto original: `\"` é um byte só, que ocupa dois.
#[derive(Clone, Copy)]
struct Byte {
    c: u8,
    tamanho: u16,
    inicio: usize,
}

impl Byte {
    fn fim(self) -> usize {
        self.inicio + usize::from(self.tamanho)
    }
}

/// Trecho entre aspas, com as aspas, e o conteúdo dele em `Leitor::dentro`. Trechos colados, como
/// `'a'\''b'`, são um só.
struct Trecho {
    inicio: usize,
    fim: usize,
    de: usize,
    ate: usize,
}

pub(crate) struct Leitor {
    bytes: Vec<Byte>,
    palavras: Vec<(usize, usize)>,
    trechos: Vec<Trecho>,
    dentro: Vec<Byte>,
    /// O último trecho lido por dentro.
    filho: Option<(usize, Box<Leitor>)>,
}

impl Leitor {
    pub(crate) fn novo(texto: &str) -> Leitor {
        let bytes: Vec<Byte> = texto
            .bytes()
            .enumerate()
            .map(|(inicio, c)| Byte {
                c,
                tamanho: 1,
                inicio,
            })
            .collect();
        Leitor::ler(bytes)
    }

    /// Fim da palavra em que está o valor, no nível de aspas em que está a opção.
    pub(crate) fn fim(&mut self, comando: usize, opcao: usize, valor: usize) -> Option<usize> {
        self.fim_no_nivel(comando, opcao, valor, 0)
    }

    fn fim_no_nivel(
        &mut self,
        comando: usize,
        opcao: usize,
        valor: usize,
        nivel: usize,
    ) -> Option<usize> {
        let n = self.trechos.partition_point(|t| t.fim <= opcao);
        let trecho = self
            .trechos
            .get(n)
            .filter(|t| t.inicio < opcao && valor < t.fim);
        if let Some(t) = trecho {
            if nivel >= FUNDO {
                return None;
            }
            if self.filho.as_ref().is_none_or(|(lido, _)| *lido != n) {
                let filho = Leitor::ler(self.dentro.get(t.de..t.ate)?.to_vec());
                self.filho = Some((n, Box::new(filho)));
            }
            if let Some(fim) = self.a_parte(t, valor) {
                return Some(fim);
            }
            let (_, filho) = self.filho.as_mut()?;
            return filho.fim_no_nivel(comando, opcao, valor, nivel + 1);
        }
        // `5 " de tela e "mysql`: nome de comando colado a uma aspa que fecha é sinal de aspa solta
        // antes, e a leitura está trocada.
        let antes = self.trechos.partition_point(|t| t.fim <= comando);
        let colado = antes.checked_sub(1).and_then(|a| self.trechos.get(a));
        if colado.is_some_and(|t| t.fim == comando) {
            return None;
        }
        let p = self.palavras.partition_point(|p| p.1 <= valor);
        let (inicio, fim) = *self.palavras.get(p)?;
        // O valor pode começar numa aspa de fora, que não existe neste nível: vale o byte seguinte.
        let b = self.bytes.partition_point(|b| b.fim() <= valor);
        let comeca = self.bytes.get(b).is_some_and(|b| b.inicio == inicio);
        let fim = self.junta_no_meio(inicio, fim).unwrap_or(fim);
        (inicio <= valor || comeca).then_some(fim)
    }

    /// `a'na:X Y'`: no valor, a aspa entre letras abre um trecho se fechar na mesma linha, no fim de
    /// uma palavra. A de "hunter's" não fecha.
    fn junta_no_meio(&self, inicio: usize, fim: usize) -> Option<usize> {
        let t = &self.bytes;
        let palavra = t.partition_point(|b| b.inicio < inicio);
        let depois = t.partition_point(|b| b.inicio < fim);
        let abre = (palavra..depois).find(|i| t[*i].c == b'\'')?;
        let fecha = fechamento(t.get(abre..t.len().min(abre + SENHA))?, 0)? + abre;
        let mesma_linha = t[abre..fecha].iter().all(|b| b.c != b'\n');
        let termina = t.get(fecha + 1).is_none_or(|b| separa(b.c));
        (comum(t, palavra, abre) && mesma_linha && termina).then(|| t[fecha].fim())
    }

    fn ler(bytes: Vec<Byte>) -> Leitor {
        let t = bytes.as_slice();
        let mut l = Leitor {
            bytes: Vec::new(),
            palavras: Vec::new(),
            trechos: Vec::new(),
            dentro: Vec::new(),
            filho: None,
        };
        // Índice do começo da palavra aberta e fim dela até aqui.
        let mut palavra: Option<(usize, usize)> = None;
        // O último trecho está colado ao byte atual.
        let mut colado = false;
        // Aspas que não fecham até o fim do texto: daí em diante, são texto comum.
        let mut sem_par = [false; 2];
        let mut i = 0;
        while let Some(&b) = t.get(i) {
            if separa(b.c) {
                if let Some((de, fim)) = palavra.take() {
                    l.palavras.push((t[de].inicio, fim));
                }
                colado = false;
                i += 1;
                continue;
            }
            if b.c == b'\\' {
                let continua = continuacao(t, i);
                if continua > 0 {
                    i += continua;
                    continue;
                }
                let escapado = t.get(i + 1).copied().unwrap_or(b);
                let de = palavra.map_or(i, |p| p.0);
                palavra = Some((de, escapado.fim()));
                colado = colado && matches!(escapado.c, b'"' | b'\'');
                if let Some(trecho) = l.trechos.last_mut().filter(|_| colado) {
                    // O `'\''` inteiro é uma aspa: a que fecha, a escapada e a que reabre.
                    let reabre = t.get(i + 2).filter(|r| r.c == escapado.c);
                    let inicio = trecho.fim - 1;
                    let fim = reabre.map_or(escapado.fim(), |r| r.fim());
                    l.dentro.push(Byte {
                        c: escapado.c,
                        tamanho: u16::try_from(fim - inicio).unwrap_or(u16::MAX),
                        inicio,
                    });
                    trecho.fim = escapado.fim();
                    trecho.ate = l.dentro.len();
                }
                i += 2;
                continue;
            }
            let de = palavra.map_or(i, |p| p.0);
            let qual = usize::from(b.c == b'\'');
            let aspa = matches!(b.c, b'"' | b'\'') && !sem_par[qual] && !comum(t, de, i);
            let fecha = if aspa { fechamento(t, i) } else { None };
            let Some(fecha) = fecha else {
                sem_par[qual] |= aspa;
                palavra = Some((de, b.fim()));
                colado = false;
                i += 1;
                continue;
            };
            if !colado {
                l.trechos.push(Trecho {
                    inicio: b.inicio,
                    fim: 0,
                    de: l.dentro.len(),
                    ate: 0,
                });
            }
            conteudo(&t[i + 1..fecha], b.c, &mut l.dentro);
            if let Some(trecho) = l.trechos.last_mut() {
                trecho.fim = t[fecha].fim();
                trecho.ate = l.dentro.len();
            }
            palavra = Some((de, t[fecha].fim()));
            colado = true;
            i = fecha + 1;
        }
        if let Some((de, fim)) = palavra {
            l.palavras.push((t[de].inicio, fim));
        }
        l.bytes = bytes;
        l
    }

    /// `5 " de tela e mysql -p'X" Y'`: a aspa solta parece fechar no meio da senha, que fica com a
    /// dela aberta. As duas não valem juntas: vale a da senha, lida à parte.
    fn a_parte(&self, trecho: &Trecho, valor: usize) -> Option<usize> {
        let t = &self.bytes;
        let abre = t.partition_point(|b| b.inicio < trecho.inicio);
        let branco = |b: &Byte| b.c.is_ascii_whitespace();
        let antes = t[..abre].iter().rev().take(SENHA).find(|b| !branco(b))?;
        let solta = t.get(abre + 1).is_some_and(branco)
            && t.get(abre.checked_sub(1)?).is_some_and(branco)
            && !b":,[{(=".contains(&antes.c);
        let v = t.partition_point(|b| b.inicio < valor);
        // Na senha do `curl`, a aspa vem antes do usuário: também é o começo do valor.
        let aspa = t.get(v).filter(|b| matches!(b.c, b'"' | b'\''))?;
        let fecha = fechamento(t.get(v..t.len().min(v + SENHA))?, 0)? + v;
        // Se fecha dentro do trecho, as duas valem.
        if !solta || aspa.inicio != valor || t[fecha].inicio < trecho.fim {
            return None;
        }
        let fim = t[fecha..].iter().take_while(|b| !separa(b.c)).last()?;
        Some(fim.fim())
    }
}

/// O que termina uma palavra fora das aspas.
fn separa(c: u8) -> bool {
    c.is_ascii_whitespace() || b";&|()<>`".contains(&c)
}

/// Um byte só no lugar dos dois do escape.
fn junta(barra: Byte, escapado: Byte, c: u8) -> Byte {
    Byte {
        c,
        tamanho: barra.tamanho + escapado.tamanho,
        inicio: barra.inicio,
    }
}

/// Quantos bytes tem a continuação de linha que começa em `i`; 0 se não for uma.
fn continuacao(t: &[Byte], i: usize) -> usize {
    let igual = |n: usize, c: u8| t.get(i + n).is_some_and(|b| b.c == c);
    match () {
        () if igual(1, b'\n') => 2,
        () if igual(1, b'\r') && igual(2, b'\n') => 3,
        () => 0,
    }
}

/// Aspa que não abre nada: o apóstrofo de "don't" e a polegada de `27" e`.
fn comum(t: &[Byte], palavra: usize, i: usize) -> bool {
    let letra = |b: &Byte| b.c.is_ascii_alphabetic() || !b.c.is_ascii();
    let antes = &t[palavra..i];
    let depois = t.get(i + 1);
    if antes.is_empty() {
        return false;
    }
    if t[i].c == b'\'' {
        depois.is_some_and(letra) && antes.iter().rev().take(32).all(letra)
    } else {
        depois.is_none_or(|b| b.c.is_ascii_whitespace())
            && antes.iter().rev().take(32).all(|b| b.c.is_ascii_digit())
    }
}

/// Índice da aspa que fecha a de `i`. Entre `'`, a barra é texto comum.
fn fechamento(t: &[Byte], i: usize) -> Option<usize> {
    let aspa = t[i].c;
    let mut j = i + 1;
    while let Some(b) = t.get(j) {
        if b.c == aspa {
            return Some(j);
        }
        j += if b.c == b'\\' && aspa == b'"' { 2 } else { 1 };
    }
    None
}

/// O texto entre as aspas, sem os escapes. O `\n` de um JSON vira a quebra de linha que ele é.
fn conteudo(t: &[Byte], aspa: u8, saida: &mut Vec<Byte>) {
    if aspa == b'\'' {
        saida.extend_from_slice(t);
        return;
    }
    let mut i = 0;
    while let Some(&b) = t.get(i) {
        let seguinte = t.get(i + 1).filter(|_| b.c == b'\\');
        let (lido, passo) = match seguinte {
            Some(&s) if matches!(s.c, b'"' | b'\\' | b'$' | b'`') => (junta(b, s, s.c), 2),
            Some(&s) if matches!(s.c, b'n' | b'r' | b't') => {
                let c = match s.c {
                    b'n' => b'\n',
                    b'r' => b'\r',
                    _ => b'\t',
                };
                (junta(b, s, c), 2)
            }
            _ => (b, 1),
        };
        saida.push(lido);
        i += passo;
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    /// A palavra em que está `X`, com a opção no espaço antes de `-p`.
    fn palavra(texto: &str) -> Option<&str> {
        let opcao = texto.find(" -p")?;
        let fim = Leitor::novo(texto).fim(opcao, opcao, opcao + 3)?;
        texto.get(opcao + 3..fim)
    }

    #[test]
    fn a_palavra_acaba_onde_o_shell_diz() {
        for (texto, esperado) in [
            ("m -pX y", "X"),
            ("m -p'X y' z", "'X y'"),
            (r"m -p'X y\' z", r"'X y\'"),
            (r"m -p'X'\'' y' z", r"'X'\'' y'"),
            (r"m -pX\ y z", r"X\ y"),
            ("m -pX;y", "X"),
            ("e \"a\nb\" && m -p'X\", y' z", "'X\", y'"),
            ("don't m -p'X y' z", "'X y'"),
            ("27\" e m -p\"X y\" z", "\"X y\""),
            (r"sh -c 'm -p'\''X y'\'' z'", r"'\''X y'\''"),
            (r#"sh -c "m -p\"X y\" z""#, r#"\"X y\""#),
            (r#"{"c":"m -pX","u":"y"}"#, "X"),
            (r#"{"c":"a\nm -p\"X y\"\nz"}"#, r#"\"X y\""#),
            ("m -pX \\\n y", "X"),
        ] {
            assert_eq!(palavra(texto), Some(esperado), "{texto}");
        }
    }

    /// Além do último nível não há leitura, e o tempo continua proporcional ao texto.
    #[test]
    fn aspas_fundas_demais_nao_sao_lidas() {
        let embrulhar = |texto: &str, vezes: usize| {
            (0..vezes).fold(texto.to_string(), |t, _| {
                let t = t.replace('\\', "\\\\").replace('"', "\\\"");
                format!("sh -c \"{t}\"")
            })
        };
        assert!(palavra(&embrulhar("m -pX y", FUNDO)).is_some());
        assert_eq!(palavra(&embrulhar("m -pX y", FUNDO + 1)), None);

        let texto = embrulhar(&"\"m -pabc d; \"".repeat(1000), FUNDO + 1);
        let antes = std::time::Instant::now();
        let mut leitor = Leitor::novo(&texto);
        for (opcao, _) in texto.match_indices(" -p") {
            assert_eq!(leitor.fim(opcao, opcao, opcao + 3), None);
        }
        let passou = antes.elapsed();
        assert!(passou < std::time::Duration::from_secs(5), "{passou:?}");
    }
}
