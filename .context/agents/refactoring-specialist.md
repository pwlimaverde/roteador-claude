---
type: agent
name: Refactoring Specialist
description: Identify code smells and improvement opportunities
agentType: refactoring-specialist
phases: [E]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---

## Responsibilities

- Mover regras espalhadas nos comandos para `rust/nucleo`.
- Identificar duplicação entre `rust/cli` e `rust/ferramentas`.
- Manter `rust/nucleo` sem I/O.
- Simplificar os comandos de `rust/cli` — devem apenas orquestrar.

## Key Smells to Watch

- Gancho com regra de política → mover para `rust/nucleo`.
- I/O dentro de `rust/nucleo` → devolver para `rust/cli`.
- Leitura de JSON repetida → centralizar em um só lugar.
- Código específico de plataforma espalhado → isolar.

## Available Skills

| Skill | Description |
|-------|-------------|
| [refactoring](../../.context/skills/refactoring/SKILL.md) | Refatorar código com segurança sem mudar comportamento |
