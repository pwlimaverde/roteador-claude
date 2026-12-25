# serde e serde_json (núcleo e CLI)

- Versões travadas: **serde 1.0.230**, **serde_json 1.0.157** (`rust/Cargo.lock`).
- Fonte conferida: Context7 `/websites/rs_serde_json_serde_json`, em 2026-12-24.

Decisões de uso:

- `serde_json` com a feature **`preserve_order`**: o `Map` mantém a ordem de inserção.
  Empates (ex.: probabilidades iguais) se resolvem pela ordem das chaves.
- O núcleo trabalha sobre `serde_json::Value`, não structs tipadas: configuração e estado
  aceitam campos ausentes ou desconhecidos (`rust/nucleo/src/json.rs`).
- O formato gravado é estável e fica em `rust/nucleo/src/formato.rs` (`compacto` e `recuado`),
  UTF-8 sem escape. O corpus compara essa saída.
