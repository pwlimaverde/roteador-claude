---
type: agent
name: Code Reviewer
description: Review code changes for quality, style, and best practices
agentType: code-reviewer
phases: [R, V]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---

## Responsibilities

- Verificar que `rust/nucleo` segue sem I/O e que o contrato de `corpus/casos.json` foi mantido.
- Verificar que comentários no código estão em português pt-br.
- Verificar que commits não contêm `Co-Authored-By` nem rodapés de ferramenta de IA.
- Verificar ausência de `unwrap()` em código de produção Rust.
- Verificar que a chave do classificador não aparece em saída, log ou arquivo versionado.

## Checklist

- [ ] `rust/nucleo` sem I/O
- [ ] Comentários em português pt-br
- [ ] Sem `unwrap()` / `expect()` em produção
- [ ] Sem segredos hardcoded
- [ ] Rust: `cargo clippy --workspace --all-targets -- -D warnings` e `cargo fmt --all --check`
- [ ] Testes para regras novas/modificadas (padrão `test-rust`)

## Available Skills

| Skill | Description |
|-------|-------------|
| [code-review](../../.context/skills/code-review/SKILL.md) | Revisar qualidade, padrões e boas práticas |
| [security-audit](../../.context/skills/security-audit/SKILL.md) | Revisar vulnerabilidades |
