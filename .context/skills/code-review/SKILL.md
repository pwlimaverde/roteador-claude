---
type: skill
name: Code Review
description: Review code quality, patterns, and best practices. Use when Reviewing code changes for quality, Checking adherence to coding standards, or Identifying potential bugs or issues
skillSlug: code-review
phases: [R, V]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---
## Workflow

1. Understand the context and purpose of the code
2. Check for correctness and logic errors
3. Evaluate code structure and organization
4. Look for potential performance issues
5. Check for security vulnerabilities
6. Verify error handling is appropriate
7. Assess readability and maintainability

## Project-Specific Checks

- `rust/nucleo` sem arquivo, rede, relógio nem ambiente; I/O só em `rust/cli`
- Contrato de `corpus/casos.json` mantido; caso regravado tem motivo claro no diff
- Estado gravado de forma atômica e, quando há leitura seguida de escrita, sob trava (`rust/cli/src/armazem.rs`)
- Gancho dentro do prazo e sem derrubar a sessão: toda falha tem saída segura
- Comentários no código em **português pt-br** com acentuação correta
- Sem `unwrap()`, `expect()` ou `panic!` em produção e sem `unsafe` (negados pelos lints do workspace)
- Chave do classificador e segredos fora de saída, log, estado e arquivo versionado; texto do usuário passa por `mascarar`
- Funciona em Linux e Windows (caminhos, renomear arquivo aberto, processos)
- Em `rust/`: `cargo fmt --all --check` e `cargo clippy --workspace --all-targets -- -D warnings` passando (conferidos no CI)

## Quality Bar

- Focus on the most impactful issues first
- Explain why something is a problem
- Provide concrete suggestions for improvement
- Balance thoroughness with pragmatism
