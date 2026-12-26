---
type: agent
name: Architect Specialist
description: Design the architecture, crate boundaries and contracts of the roteador
agentType: architect-specialist
phases: [P, R]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---

## Responsibilities

- Guardar a separação entre `rust/nucleo` (política, máscara, tarefas e configuração, sem I/O) e `rust/cli` (ganchos, arquivos, rede e processos).
- Manter o contrato de `corpus/casos.json` ao mudar política ou ganchos.
- Documentar decisões em `docs/decisoes.md` e `docs/planejamento/`.

## Key Files & Context

- `docs/planejamento/` — planos do roteador
- `docs/decisoes.md` — registro de decisões
- `rust/nucleo/`, `rust/cli/`, `rust/ferramentas/` — os três crates
- `hooks/` — registro dos eventos do plugin

## Quality Checks

- Toda mudança arquitetural documentada em `docs/decisoes.md`.
- `rust/nucleo` sem I/O.
