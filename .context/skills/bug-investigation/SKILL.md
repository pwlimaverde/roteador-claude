---
type: skill
name: Bug Investigation
description: Investigate bugs systematically and perform root cause analysis. Use when Investigating reported bugs, Diagnosing unexpected behavior, or Finding the root cause of issues
skillSlug: bug-investigation
phases: [E, V]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---
## Workflow

1. Reproduza o bug de forma consistente (teste que falha > reprodução manual)
2. Identifique o comando afetado: `hook` (e o evento), `execucao`, `verificar`, `tarefa`, `compactar`, `instalar`…
3. Colete evidências: `.claude/roteador/decisoes.jsonl`, `execucao/log.jsonl` e, na continuidade, `~/.claude/roteador-continuidade/log.jsonl`
4. Separe a origem: regra pura (`rust/nucleo`) ou I/O (`rust/cli`)
5. Verifique as suspeitas clássicas: evento repetido, gravação concorrente sem trava, JSON de estado ilegível, prazo do classificador, diferença entre Linux e Windows
6. Identifique quando o bug foi introduzido (`git bisect` se necessário)
7. Formule a hipótese, confirme com teste e documente a causa raiz
8. Escreva o teste de regressão junto com o fix; bug de decisão vira também caso em `corpus/casos.json`

## Examples

**Notas de investigação (commit `5319094`):**
```
## Bug: testes interferem uns nos outros no Windows

### Investigação:
- `Temporario::novo` montava o nome da pasta com PID + hora em nanossegundos
- No Windows o relógio é grosso: dois testes simultâneos recebiam a mesma hora
- `create_dir_all` aceitava a pasta já existente e os dois a dividiam

### Causa raiz:
Hora usada como identificador único.

### Fix:
Contador atômico no nome e `create_dir`, que falha se a pasta já existe.
```

## Quality Bar

- Sempre reproduzir antes de corrigir; preferir reprodução por teste
- Reproduza num projeto temporário, com o classificador gravado; nunca no estado real de uma sessão
- Checar se o mesmo padrão existe em outros pontos
- Causa raiz documentada em pt-br; teste de regressão obrigatório no fix
- Chave ou segredo em saída, log ou estado é severidade máxima

## Resource Strategy

- Add `scripts/` only when the task is fragile, repetitive, or benefits from deterministic execution.
- Add `references/` only when details are too large or too variant-specific to keep in `SKILL.md`.
- Add `assets/` only for files that will be consumed in the final output.
- Keep extra docs out of the skill folder; prefer `SKILL.md` plus only the resources that materially help.
