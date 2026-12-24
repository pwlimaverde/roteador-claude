//! JSON no formato do `json.dumps(..., ensure_ascii=False)` do Python.
//!
//! - compacto: separadores `", "` e `": "` (o padrão do Python, não o `,`/`:` do serde);
//! - recuado (`indent=n`): `,` no fim da linha e `": "`;
//! - `float` como o `repr` do Python (`1e-05`, `1e+16`, `2.0`).
//!
//! O conteúdo lido de volta é o mesmo de qualquer forma; o formato igual deixa os arquivos
//! dos dois motores trocáveis byte a byte (logs JSONL, `estado.json`, cache do catálogo).

use serde::Serialize;
use serde_json::ser::Formatter;
use serde_json::Value;
use std::io::{self, Write};

/// `repr(float)` do Python (forma mais curta que volta ao mesmo valor).
pub fn repr_float(valor: f64) -> String {
    if valor.is_nan() {
        return "NaN".into();
    }
    if valor.is_infinite() {
        return if valor > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    // `{:e}` sem precisão dá os dígitos mais curtos: "1.2345e3", "1e-5", "-0e0".
    let bruto = format!("{valor:e}");
    let (mantissa, expoente) = bruto.split_once('e').unwrap_or((&bruto, "0"));
    let negativo = mantissa.starts_with('-');
    let digitos: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let exp: i64 = expoente.parse().unwrap_or(0);
    let sinal = if negativo { "-" } else { "" };
    if (-4..16).contains(&exp) {
        let corpo = if exp >= 0 {
            let inteiros = (exp + 1) as usize;
            if digitos.len() <= inteiros {
                format!("{digitos}{}.0", "0".repeat(inteiros - digitos.len()))
            } else {
                format!("{}.{}", &digitos[..inteiros], &digitos[inteiros..])
            }
        } else {
            format!("0.{}{digitos}", "0".repeat((-exp - 1) as usize))
        };
        return format!("{sinal}{corpo}");
    }
    let resto = &digitos[1..];
    let mantissa = if resto.is_empty() {
        digitos[..1].to_string()
    } else {
        format!("{}.{resto}", &digitos[..1])
    };
    let sinal_exp = if exp < 0 { '-' } else { '+' };
    format!("{sinal}{mantissa}e{sinal_exp}{:02}", exp.abs())
}

/// Formatador com as regras do `json.dumps` do Python.
pub struct FormatoPython {
    recuo: Option<Vec<u8>>,
    nivel: usize,
    tem_valor: bool,
}

impl FormatoPython {
    pub fn compacto() -> Self {
        FormatoPython {
            recuo: None,
            nivel: 0,
            tem_valor: false,
        }
    }

    pub fn recuado(espacos: usize) -> Self {
        FormatoPython {
            recuo: Some(vec![b' '; espacos]),
            nivel: 0,
            tem_valor: false,
        }
    }

    fn quebra<W: ?Sized + Write>(&self, w: &mut W) -> io::Result<()> {
        if let Some(r) = &self.recuo {
            w.write_all(b"\n")?;
            for _ in 0..self.nivel {
                w.write_all(r)?;
            }
        }
        Ok(())
    }

    fn separador<W: ?Sized + Write>(&self, w: &mut W, primeiro: bool) -> io::Result<()> {
        if !primeiro {
            w.write_all(if self.recuo.is_some() { b"," } else { b", " })?;
        }
        self.quebra(w)
    }
}

impl Formatter for FormatoPython {
    fn write_f64<W: ?Sized + Write>(&mut self, w: &mut W, valor: f64) -> io::Result<()> {
        w.write_all(repr_float(valor).as_bytes())
    }

    fn write_f32<W: ?Sized + Write>(&mut self, w: &mut W, valor: f32) -> io::Result<()> {
        w.write_all(repr_float(f64::from(valor)).as_bytes())
    }

    fn begin_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.nivel += 1;
        self.tem_valor = false;
        w.write_all(b"[")
    }

    fn end_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.nivel -= 1;
        if self.tem_valor {
            self.quebra(w)?;
        }
        w.write_all(b"]")
    }

    fn begin_array_value<W: ?Sized + Write>(
        &mut self,
        w: &mut W,
        primeiro: bool,
    ) -> io::Result<()> {
        self.separador(w, primeiro)
    }

    fn end_array_value<W: ?Sized + Write>(&mut self, _w: &mut W) -> io::Result<()> {
        self.tem_valor = true;
        Ok(())
    }

    fn begin_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.nivel += 1;
        self.tem_valor = false;
        w.write_all(b"{")
    }

    fn end_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.nivel -= 1;
        if self.tem_valor {
            self.quebra(w)?;
        }
        w.write_all(b"}")
    }

    fn begin_object_key<W: ?Sized + Write>(&mut self, w: &mut W, primeiro: bool) -> io::Result<()> {
        self.separador(w, primeiro)
    }

    fn begin_object_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        w.write_all(b": ")
    }

    fn end_object_value<W: ?Sized + Write>(&mut self, _w: &mut W) -> io::Result<()> {
        self.tem_valor = true;
        Ok(())
    }
}

fn serializar(valor: &Value, formato: FormatoPython) -> String {
    let mut saida = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(&mut saida, formato);
    if valor.serialize(&mut ser).is_err() {
        return "null".into();
    }
    String::from_utf8(saida).unwrap_or_else(|_| "null".into())
}

/// `json.dumps(valor, ensure_ascii=False)`.
pub fn compacto(valor: &Value) -> String {
    serializar(valor, FormatoPython::compacto())
}

/// `json.dumps(valor, ensure_ascii=False, indent=n)`.
pub fn recuado(valor: &Value, espacos: usize) -> String {
    serializar(valor, FormatoPython::recuado(espacos))
}

#[cfg(test)]
mod testes {
    use super::*;
    use serde_json::json;

    #[test]
    fn floats_como_o_repr() {
        assert_eq!(repr_float(1.0), "1.0");
        assert_eq!(repr_float(0.5), "0.5");
        assert_eq!(repr_float(-0.0), "-0.0");
        assert_eq!(repr_float(1e-5), "1e-05");
        assert_eq!(repr_float(0.0001), "0.0001");
        assert_eq!(repr_float(1e16), "1e+16");
        assert_eq!(repr_float(1e15), "1000000000000000.0");
        assert_eq!(repr_float(1766600000.123_456_7), "1766600000.1234567");
        assert_eq!(repr_float(1.5e-7), "1.5e-07");
        assert_eq!(repr_float(123.456), "123.456");
    }

    #[test]
    fn separadores() {
        let v = json!({"a": [1, 2.0, {"b": null}], "c": "ã", "d": [], "e": {}});
        assert_eq!(
            compacto(&v),
            r#"{"a": [1, 2.0, {"b": null}], "c": "ã", "d": [], "e": {}}"#
        );
        assert_eq!(
            recuado(&json!({"a": [1], "b": {}}), 1),
            "{\n \"a\": [\n  1\n ],\n \"b\": {}\n}"
        );
    }
}
