---
type: skill
name: Feature Breakdown
description: Break down features into implementable tasks. Use when Planning new feature implementation, Breaking large tasks into smaller pieces, or Creating implementation roadmap
skillSlug: feature-breakdown
phases: [P]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---
## Workflow

1. Entenda o requisito completo e veja o que já existe em `docs/planejamento/`, `docs/checklist.md` e `docs/decisoes.md`
2. Decomponha seguindo as camadas do projeto: contrato (`corpus/casos.json`, configuração) → regra pura em `rust/nucleo` → I/O em `rust/cli` → superfície do plugin (`hooks/`, `commands/`, `skills/`) → documentação
3. Cada tarefa deve ser independente e testável, com critério de aceite explícito
4. Mapeie dependências entre tarefas e o que pode andar em paralelo
5. Sinalize riscos e decisões em aberto cedo
6. Para features não triviais, finalize com a skill `plan-restructuring`

## Examples

**Decomposição (padrão do projeto):**
```
## Feature: tirar uma skill do classificador em todos os projetos

### Tarefa 1: configuração
- Variável ROTEADOR_FORA_DO_CLASSIFICADOR no `.env` do usuário
- Aceite: soma com `catalogo.fora_do_classificador`, sem substituir

### Tarefa 2: catálogo
- Skill de fora não vai ao classificador, mas `$nome` ainda a chama
- Aceite: teste em rust/cli/tests/catalogo.rs

### Tarefa 3: diagnóstico e documentação
- `roteador catalogo` mostra o motivo da omissão; README e CHANGELOG atualizados
- Aceite: `roteador validar` aceita o nome curto

### Dependências: 2 depende de 1; 3 depende de 2.
```

## Quality Bar

- Tarefa pequena; critério de aceite verificável (teste ou caso do corpus)
- Respeitar a fronteira: `rust/nucleo` sem I/O
- Toda feature diz o que acontece em falha, em Linux e em Windows
- Riscos e decisões em aberto documentados no plano, não descobertos na execução

## Resource Strategy

- Add `scripts/` only when the task is fragile, repetitive, or benefits from deterministic execution.
- Add `references/` only when details are too large or too variant-specific to keep in `SKILL.md`.
- Add `assets/` only for files that will be consumed in the final output.
- Keep extra docs out of the skill folder; prefer `SKILL.md` plus only the resources that materially help.
