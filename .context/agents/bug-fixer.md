---
type: agent
name: Bug Fixer
description: Analyze bug reports and error messages
agentType: bug-fixer
phases: [E, V]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---

## Responsibilities

- Isolar a causa raiz antes de propor solução.
- Verificar idempotência: checar se envolve evento de gancho repetido ou retomada duplicada.
- Verificar estado: arquivos em `.claude/roteador/` (travas, gravação concorrente, sessões).
- Verificar plataforma: diferenças entre Linux e Windows.
- Corrigir sem introduzir regressões no contrato de `corpus/casos.json`.

## Investigation Flow

1. Identificar o comando afetado (`hook`, `execucao`, `verificar`, `tarefa`, `compactar`…).
2. Verificar o registro de decisões (`.claude/roteador/decisoes.jsonl`) para rastrear o evento.
3. Checar se o problema é na regra pura (`rust/nucleo`) ou no I/O (`rust/cli`).
4. Para bugs de decisão: reproduzir como caso no corpus (`roteador-ferramentas corpus conferir`, no CI).
5. Para bugs do classificador: conferir tempo limite, chave ausente e o nível usado em falha.

## Available Skills

| Skill | Description |
|-------|-------------|
| [bug-investigation](../../.context/skills/bug-investigation/SKILL.md) | Investigar bugs sistematicamente e análise de causa raiz |
