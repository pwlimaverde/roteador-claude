# serde e serde_json (núcleo e CLI do motor Rust)

- Versões travadas: **serde 1.0.230**, **serde_json 1.0.157** (`rust/Cargo.lock`).
- Fonte conferida: Context7 `/websites/rs_serde_json_serde_json`, em 2026-12-24.

Decisões de uso:

- `serde_json` com a feature **`preserve_order`**: o `Map` mantém a ordem de inserção,
  como o `dict` do Python. Empates (ex.: probabilidades iguais no `sorted` estável) se
  resolvem pela ordem das chaves, e a paridade depende disso.
- O núcleo trabalha sobre `serde_json::Value` (não structs tipadas) para reproduzir a
  semântica de `dict.get`, verdade e números do Python (`rust/nucleo/src/json.rs`).
- Gravação com recuo igual ao Python: `PrettyFormatter::with_indent` (1 espaço nos
  arquivos de estado, 2 na saída de `tarefa mostrar`), `\n` no fim, UTF-8 sem escape
  (`ensure_ascii=False`).
- `politica` imprime com as chaves ordenadas (equivale a `sort_keys=True`).
