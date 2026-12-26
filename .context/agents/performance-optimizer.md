---
type: agent
name: Performance Optimizer
description: Reduce hook latency, binary size and classifier payload
agentType: performance-optimizer
phases: [E, V]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---

## Responsibilities

- Identificar gargalos no gancho (tempo por mensagem e partida do binário).
- Controlar o tamanho do binário (abaixo de 6 MB) e do payload enviado ao classificador.
- Evitar releitura repetida de catálogo, transcrição e estado.

## Key Bottlenecks

- **Classificador**: a chamada de rede domina o tempo do gancho; respeitar o tempo limite configurado.
- **Catálogo**: descoberta de skills e agentes a cada mensagem.
- **Arquivos de estado**: travas e logs que crescem.

## Quality Checks

- `roteador-ferramentas medir` (no CI) para partida e tempo.
- Tamanho do binário conferido no job `binarios`.
