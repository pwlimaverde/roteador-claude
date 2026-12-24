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

/// `a or b` do Python.
pub fn ou<'a>(a: &'a Value, b: &'a Value) -> &'a Value {
    if verdadeiro(a) {
        a
    } else {
        b
    }
}

/// `str(valor)` do Python para os tipos do JSON (texto puro, `None`, `True`, `1.0`).
pub fn texto_py(valor: &Value) -> String {
    match valor {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) if n.is_f64() => crate::pyjson::repr_float(n.as_f64().unwrap_or(0.0)),
        Value::Number(n) => n.to_string(),
        // `repr` de lista/dicionário: aproximação pelo JSON (caso que não ocorre nos textos).
        outro => crate::pyjson::compacto(outro),
    }
}

/// Texto não vazio (`if x` sobre um `str`), senão `None`.
pub fn texto_cheio(valor: &Value) -> Option<&str> {
    valor.as_str().filter(|s| !s.is_empty())
}

/// `d.setdefault(chave, {})` garantindo objeto (troca o que não for objeto).
pub fn objeto_mut<'a>(mapa: &'a mut Map<String, Value>, chave: &str) -> &'a mut Map<String, Value> {
    let entrada = mapa
        .entry(chave.to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !entrada.is_object() {
        *entrada = Value::Object(Map::new());
    }
    match entrada {
        Value::Object(m) => m,
        _ => unreachable_objeto(),
    }
}

/// `d.setdefault(chave, [])` garantindo lista.
pub fn lista_mut<'a>(mapa: &'a mut Map<String, Value>, chave: &str) -> &'a mut Vec<Value> {
    let entrada = mapa
        .entry(chave.to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    if !entrada.is_array() {
        *entrada = Value::Array(Vec::new());
    }
    match entrada {
        Value::Array(v) => v,
        _ => unreachable_lista(),
    }
}

// Ramos impossíveis (o valor acabou de ser garantido); sem `panic!`, que o lint proíbe.
fn unreachable_objeto() -> &'static mut Map<String, Value> {
    Box::leak(Box::new(Map::new()))
}

fn unreachable_lista() -> &'static mut Vec<Value> {
    Box::leak(Box::new(Vec::new()))
}
