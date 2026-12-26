---
type: agent
name: Backend Specialist
description: Implement the Rust engine (rules in rust/nucleo, hooks and commands in rust/cli)
agentType: backend-specialist
phases: [P, E]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---

## Responsibilities

- Implementar regras puras em `rust/nucleo` e o I/O (ganchos, estado, rede) em `rust/cli`.
- Garantir que repetir um evento de gancho não duplica tarefa nem execução.
- Manter o contrato de `corpus/casos.json` com o binário `roteador`.

## Stack

Rust 1.89+: clap (CLI), serde/serde_json com `preserve_order`, ureq + rustls (cliente HTTP síncrono, sem tokio), thiserror, jiff.

## Quality Checks

- `cargo clippy --workspace --all-targets -- -D warnings` sem erros.
- `cargo fmt --all --check` para formatação.
- Testes em `rust/cli/tests/`; padrão da skill `test-rust`. Validação pelo CI (Linux e Windows).
- Sem `unwrap()`, `expect()` ou `panic!` em código de produção (negados pelos lints do workspace).
