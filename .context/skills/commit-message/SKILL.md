---
type: skill
name: Commit Message
description: Generate commit messages that follow conventional commits and repository scope conventions. Use when Creating git commits after code changes, Writing commit messages for staged changes, or Following conventional commit format for the project
skillSlug: commit-message
phases: [E, C]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---
## Workflow

1. Review the staged changes using `git diff --staged`
2. Identify the type of change (feat, fix, docs, refactor, test, chore)
3. Write a concise subject line in pt-br
4. Add body if needed to explain "why" not "what"
5. Reference the decision (`D66`) or plan if applicable

## Examples

**Feature commit:**
```
feat: economia automática da sessão coordenadora (compactação por tamanho, resumo com tarefas e resposta direta)
```

**Bug fix commit:**
```
fix: pasta temporária dos testes única mesmo com relógio grosso (Windows)
```

**Merge na `dev`:**
```
merge: feature/economia-automatica -> dev (economia automática)
```

## Quality Bar

- Assunto diz o que mudou, sem ponto final
- Use body to explain why, not what
- One logical change per commit

## Project-Specific Rules

- Mensagem sempre em **pt-br**, com acentuação correta (`docs/gitflow.md`)
- **Nunca** citar ferramenta, modelo ou autoria automática (nem `Co-Authored-By`, nem rodapé gerado)
- Branch de origem segue o gitflow: `feature/` sai da `dev`; `release/` e `hotfix/` voltam para `main` e `dev`
