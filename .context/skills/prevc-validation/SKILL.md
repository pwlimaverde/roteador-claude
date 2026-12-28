---
type: skill
name: PREVC Validation
description: Fase V (Validation) do workflow PREVC - Verificar que funciona. Ativar após conclusão da fase E (Execution), quando o código está implementado e pronto para testes e review.
skillSlug: prevc-validation
phases: [V]
skills: [test-generation, pr-review, code-review]
trigger: auto
generated: 2026-05-31
status: filled
scaffoldVersion: "2.0.0"
---

# PREVC - Validation (Fase V)

Workflow para a fase de validação do sistema PREVC.

## Objetivo

Verificar que a implementação funciona e atende aos critérios de aceite.

## Quando Ativar

- Após conclusão da fase E (Execution)
- Código implementado
- Pronto para testes e review

## Skills Associados

- [test-generation](../test-generation/SKILL.md) - Geração de testes
- [pr-review](../pr-review/SKILL.md) - Revisão da branch ou do PR
- [code-review](../code-review/SKILL.md) - Revisão de código

## Etapas

### 1. Executar Testes

```bash
cd rust
cargo test --workspace
cargo test -p roteador --test execucao   # um arquivo de integração
```

No VPS nada compila, nem o clippy abaixo: o resultado vale pelo CI (`gh run list --branch <branch>`).

### 2. Verificar Qualidade

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
```

### 3. Verificar Critérios de Aceite

Consulte o PRD e verifique cada critério:

```markdown
## Critérios de Aceite

- [x] Critério 1 - Verificado
- [x] Critério 2 - Verificado
- [ ] Critério 3 - Pendente
```

### 4. Code Review

Use o skill `code-review`:

- Verificar padrões de código
- Verificar segurança
- Verificar performance
- Verificar manutenibilidade

### 5. Publicar a branch e mesclar

```bash
git push -u origin feature/[nome]
# CI verde e revisão feita:
git switch dev && git pull --ff-only
git merge --no-ff feature/[nome]
git push origin dev
```

O projeto não usa PR para `feature/*` (`docs/gitflow.md`). Se houver um, siga `pr-review`.

### 6. Conferir a `dev`

- Esperar o CI da `dev` ficar verde
- Corrigir na branch e repetir, se falhar

## Checklist de Validação

### Funcionalidade
- [ ] Feature funciona conforme especificado
- [ ] Edge cases tratados
- [ ] Erros tratados graciosamente

### Qualidade
- [ ] Código legível e manutenível
- [ ] Sem código duplicado
- [ ] Documentação adequada

### Segurança
- [ ] Chave e segredos fora de saída, log e estado
- [ ] Configuração do repositório tratada como não confiável
- [ ] Input validado

### Performance
- [ ] Gancho dentro do prazo
- [ ] Binário abaixo de 6 MB (job `binarios`)

## Outputs

| Arquivo | Descrição |
|---------|-----------|
| `test-report.md` | Relatório de testes |
| Merge na `dev` | Branch revisada e mesclada com `--no-ff` |

## Gate para Próxima Fase

Antes de ir para Confirmation (C):

- [ ] Testes passando
- [ ] Code review aprovado
- [ ] Critérios de aceite verificados
- [ ] Branch mesclada na `dev` com CI verde

## Atualizar Status

```yaml
# .context/workflow/status.yaml
phases:
  V:
    status: completed
    outputs:
      - path: ".context/workflow/docs/test-report.md"
```

## Próxima Fase

→ [prevc-confirmation](../prevc-confirmation/SKILL.md)
