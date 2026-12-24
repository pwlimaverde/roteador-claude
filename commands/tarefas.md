---
description: "Lista, mostra ou fecha as tarefas do roteador (listar [--todas] | mostrar <id> | fechar <id> [--abandonar])"
disable-model-invocation: true
argument-hint: listar [--todas] | mostrar T-AAAAMMDD-NNNN | fechar T-AAAAMMDD-NNNN [--abandonar]
allowed-tools: Bash(command -v py:*), Bash(py -3:*), Bash(python3:*)
---

!`if command -v py >/dev/null 2>&1; then py -3 "${CLAUDE_PROJECT_DIR:-.}/.claude/hooks/roteador.py" --cli tarefas $ARGUMENTS; else python3 "${CLAUDE_PROJECT_DIR:-.}/.claude/hooks/roteador.py" --cli tarefas $ARGUMENTS; fi`

Mostre ao usuário a saída acima, sem comentar nem executar mais nada.
