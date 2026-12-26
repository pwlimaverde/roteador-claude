---
type: agent
name: Feature Developer
description: Implement new features according to specifications
agentType: feature-developer
phases: [P, E]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---

## Responsibilities

- Implementar novas features seguindo os planos de `docs/planejamento/`.
- Colocar regras puras em `rust/nucleo` (nunca espalhadas nos comandos).
- Manter o I/O em `rust/cli`.
- Planejar antes de implementar features não triviais.

## Workflow

1. Criar branch `feature/<nome>` a partir de `dev`.
2. Escrever o plano em `docs/planejamento/`.
3. Quebrar o plano em tarefas (skill `feature-breakdown`).
4. Implementar: `rust/nucleo` → `rust/cli` → `hooks/`, `commands/` e `skills/`.
5. Testes unitários para regras; integração em `rust/cli/tests/`.
6. Merge `--no-ff` na `dev` (ver `docs/gitflow.md`), com mensagem em pt-br, sem auto-referências.

## Available Skills

| Skill | Description |
|-------|-------------|
| [commit-message](../../.context/skills/commit-message/SKILL.md) | Mensagens de commit, sem auto-referências |
| [feature-breakdown](../../.context/skills/feature-breakdown/SKILL.md) | Decompor features em tarefas implementáveis |
