---
type: skill
name: PREVC Confirmation
description: Fase C (Confirmation) do workflow PREVC - Entregar e documentar. Ativar após conclusão da fase V (Validation), com testes passando e branch mesclada na dev. Inclui gate obrigatório de final-review antes do arquivamento.
skillSlug: prevc-confirmation
phases: [C]
skills: [prevc-final-review, documentation, commit-message]
trigger: auto
generated: 2026-05-31
status: filled
scaffoldVersion: "2.0.0"
---

# PREVC - Confirmation (Fase C)

Workflow para a fase de confirmação do sistema PREVC.

## Objetivo

Documentar a entrega, atualizar changelog e fazer handoff.

## Quando Ativar

- Após conclusão da fase V (Validation)
- Testes passando
- Branch mesclada na `dev`

## Skills Associados

- [prevc-final-review](../prevc-final-review/SKILL.md) - **Gate obrigatório**: auditoria final (subagente Opus) antes de arquivar
- [documentation](../documentation/SKILL.md) - Documentação
- [commit-message](../commit-message/SKILL.md) - Mensagens de commit

## Etapas

### 0. Gate de Final Review (OBRIGATÓRIO antes de arquivar)

**Antes de qualquer outra etapa desta fase**, executar o skill
[prevc-final-review](../prevc-final-review/SKILL.md):

1. Lançar subagente com **modelo Opus** que carrega o plano aprovado e audita o
   diff da implementação (`git diff <base>...<head>`) contra o planejado.
2. O subagente **corrige automaticamente** todos os desvios/erros e revalida
   (`cargo fmt`, `clippy` e testes); no VPS, o agente principal faz o commit e espera o CI.
3. O relatório é salvo em `.context/workflow/docs/final-review.md`.

> **Só prosseguir para o arquivamento (etapa 5) com veredito CONFORME ou CORRIGIDO
> e CI verde.** O gate corrige os desvios em vez de
> parar. Se a branch já foi mesclada, as correções vão numa `feature/*` nova a partir da `dev`.

### 1. Atualizar Documentação

Se necessário, atualize:

```
README.md               # Uso e comandos
docs/
├── decisoes.md         # Decisões e motivos
├── libs/               # Bibliotecas usadas
└── planejamento/       # Planos
```

### 2. Gerar Changelog

Adicione entrada em `CHANGELOG.md`:

```markdown
## [X.Y.Z] — YYYY-MM-DD

### Acrescentado
- Nova feature X
- Comando Y

### Alterado
- Refatoração do módulo Z

### Corrigido
- Bug W corrigido
```

### 3. Atualizar README (se necessário)

Se a feature adiciona comandos ou configurações novas, atualize o README relevante.

### 4. Notificar Stakeholders

- Comunicar conclusão
- Documentar onde encontrar a feature
- Fornecer instruções de uso

### 5. Arquivar Plano

Mova o plano para arquivo:

```bash
mkdir -p .context/plans/archive
git mv .context/plans/[slug].md .context/plans/[slug]/[slug].md
git mv .context/plans/[slug] .context/plans/archive/[slug]
```

### 6. Atualizar Status Final

```yaml
# .context/workflow/status.yaml
phases:
  C:
    status: completed
    outputs:
      - path: "CHANGELOG.md"

history:
  - phase: C
    status: completed
    timestamp: "YYYY-MM-DDTHH:MM:SSZ"
    notes: "[Nome da feature] entregue"
```

## Outputs

| Arquivo | Descrição |
|---------|-----------|
| `CHANGELOG.md` | Changelog atualizado |
| Documentação | Docs atualizados |
| Plano arquivado | Em `.context/plans/archive/` |

## Checklist Final

- [ ] **Final review executado (subagente Opus) — veredito CONFORME/CORRIGIDO**
- [ ] **Relatório salvo em `.context/workflow/docs/final-review.md`**
- [ ] Documentação atualizada
- [ ] Changelog gerado
- [ ] README atualizado (se aplicável)
- [ ] Stakeholders notificados
- [ ] Plano arquivado
- [ ] Status atualizado

## Conclusão

Após esta fase, o ciclo PREVC está completo:

```
✅ P (Planning) - Completo
✅ R (Review) - Completo
✅ E (Execution) - Completo
✅ V (Validation) - Completo
✅ C (Confirmation) - Completo
```

## Reset para Próximo Ciclo

```yaml
# .context/workflow/status.yaml
current_phase: P
phases:
  P:
    status: pending
  R:
    status: pending
  E:
    status: pending
  V:
    status: pending
  C:
    status: pending
```

## Referências

- Estado do workflow: `.context/workflow/status.yaml`
- Planos arquivados: `.context/plans/archive/`
- [README](../../../README.md) e [decisões](../../../docs/decisoes.md)
