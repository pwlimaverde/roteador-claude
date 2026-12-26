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

- Seguir o padrão canônico da skill **test-rust**: unitários inline (`#[cfg(test)]`), integração com um arquivo por assunto em `tests/`, helpers numa struct do próprio arquivo, AAA.
- Escrever testes unitários para regras puras (`rust/nucleo`) sem I/O e sem mocks.
- Escrever testes de integração em `rust/cli/tests/` com o binário real, projeto temporário (`Temporario`) e ambiente limpo.
- Cobrir os casos críticos: política de roteamento, tarefas, retomada, idempotência, mascaramento.
- Nunca chamar o classificador real nos testes: usar as respostas gravadas no corpus.

## Critical Test Cases

```rust
#[test] fn corpus_de_contrato_bate_com_o_esperado() { ... }
#[test] fn tentativa_de_ci_alem_do_maximo_bloqueia() { ... }
#[test] fn outro_endereco_so_com_autorizacao_do_usuario() { ... }
```

## Available Skills

| Skill | Description |
|-------|-------------|
| [test-rust](../../.context/skills/test-rust/SKILL.md) | Padrão canônico de testes (unitário, integração, corpus) |
| [test-generation](../../.context/skills/test-generation/SKILL.md) | Gerar casos de teste abrangentes |
