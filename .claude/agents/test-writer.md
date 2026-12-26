---
type: agent
name: Test Writer
description: Write comprehensive unit and integration tests
agentType: test-writer
phases: [E, V]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---

## Responsibilities

- Seguir o padrão canônico da skill **test-rust**: unitários inline (`#[cfg(test)]`), integração em `tests/` com agregador `integration_tests.rs` + submódulos, helpers em `tests/common/mod.rs`, AAA, `anyhow::Result<()>` com `?`.
- Escrever testes unitários para regras puras (`rust/nucleo`) sem I/O e sem mocks.
- Escrever testes de integração em `rust/cli/tests/` com projeto temporário.
- Cobrir os casos críticos: política de roteamento, tarefas, retomada, idempotência, mascaramento.
- Nunca chamar o classificador real nos testes: usar as respostas gravadas no corpus.

## Critical Test Cases

```rust
#[test] fn repeticao_do_gancho_nao_duplica_tarefa() { ... }
#[test] fn falha_do_classificador_usa_nivel_padrao() { ... }
#[test] fn chave_nao_aparece_na_saida() { ... }
```

## Available Skills

| Skill | Description |
|-------|-------------|
| [test-rust](./../skills/test-rust/SKILL.md) | Padrão canônico de testes da stack Rust (unitário, integração, async, banco) |
| [test-generation](./../skills/test-generation/SKILL.md) | Gerar casos de teste abrangentes |
