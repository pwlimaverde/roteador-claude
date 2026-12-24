//! Ajudas para ler `serde_json::Value` com a semântica do Python (`dict.get`, verdade, números).

use serde_json::{Map, Value};

/// Valor nulo compartilhado (o `None` de `dict.get`).
pub static NULO: Value = Value::Null;

/// `valor.get(chave)` do Python: nulo se não for objeto ou não tiver a chave.
pub fn campo<'a>(valor: &'a Value, chave: &str) -> &'a Value {
    valor
        .as_object()
        .and_then(|m| m.get(chave))
        .unwrap_or(&NULO)
}

/// Número como no Python, onde `bool` também é `int` (`True` = 1).
pub fn numero(valor: &Value) -> Option<f64> {
    match valor {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

/// Verdade do Python: nulo, falso, zero, texto/lista/objeto vazios são falsos.
pub fn verdadeiro(valor: &Value) -> bool {
    match valor {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `x or 0.0` do Python para valores numéricos.
pub fn ou_zero(valor: &Value) -> f64 {
    if verdadeiro(valor) {
        numero(valor).unwrap_or(0.0)
    } else {
        0.0
    }
}

/// Objeto vazio para `dict.get(chave, {})`.
pub fn objeto(valor: &Value) -> Map<String, Value> {
    valor.as_object().cloned().unwrap_or_default()
}
