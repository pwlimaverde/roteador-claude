---
type: skill
name: Pr Review
description: Review pull requests against team standards and best practices. Use when Reviewing a pull request before merge, Providing feedback on proposed changes, or Validating PR meets project standards
skillSlug: pr-review
phases: [R, V]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---
## Workflow

O padrão do projeto é merge local `--no-ff` na `dev`, sem PR (`docs/gitflow.md`). Use esta
skill quando houver um PR ou para revisar a branch inteira antes do merge.

1. Leia a descrição do PR (ou os commits) e o plano relacionado em `docs/planejamento/`
2. Confirme o gitflow: `feature/*` volta para a `dev`; só `release/*` e `hotfix/*` vão para a `main`
3. Verifique que o `ci.yml` está verde no head: jobs `rust`, `windows`, `release`, `plugin` e `binarios`
4. Revise arquivo por arquivo: I/O em `rust/nucleo` é bloqueio; segredo exposto é bloqueio
5. Confira o diff de `corpus/casos.json`: cada `esperado` alterado precisa de motivo
6. Cheque commits: pt-br, tipo no início, sem menção a ferramenta ou modelo
7. Verifique testes novos para regra nova e doc atualizada na mesma branch
8. Aprove, peça mudanças ou comente — distinguindo obrigatório de sugestão

## Examples

**Pedido de mudanças:**
```
Bom progresso, mas há bloqueios:

1. rust/nucleo/src/politica.rs lê variável de ambiente — o núcleo é puro;
   leia em rust/cli e passe na `Entrada`.
2. O comando novo lê o JSON, altera e grava sem trava: duas chamadas
   simultâneas perdem uma das alterações.
3. Falta teste para o classificador fora do prazo.

Sugestão (não bloqueia): usar `gravar_json` em vez de repetir a escrita.
```

## Quality Bar

- Pureza do núcleo, contrato do corpus e sigilo da chave são bloqueios, não sugestões
- Feedback específico com caminho do arquivo e alternativa concreta
- Sem `unwrap()`/`expect()` novos em produção
- Comentários e commits em pt-br
- Aprovar somente com CI verde e confiança real na mudança

## Resource Strategy

- Add `scripts/` only when the task is fragile, repetitive, or benefits from deterministic execution.
- Add `references/` only when details are too large or too variant-specific to keep in `SKILL.md`.
- Add `assets/` only for files that will be consumed in the final output.
- Keep extra docs out of the skill folder; prefer `SKILL.md` plus only the resources that materially help.
