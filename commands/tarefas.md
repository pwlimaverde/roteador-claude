---
description: "Lista, mostra ou fecha as tarefas do roteador (listar [--todas] | mostrar <id> | fechar <id> [--abandonar])"
disable-model-invocation: true
argument-hint: listar [--todas] | mostrar T-AAAAMMDD-NNNN | fechar T-AAAAMMDD-NNNN [--abandonar]
allowed-tools: Bash(${CLAUDE_PLUGIN_ROOT}/bin/roteador:*)
---

!`if [ -x "${CLAUDE_PLUGIN_ROOT}/bin/roteador" ]; then "${CLAUDE_PLUGIN_ROOT}/bin/roteador" tarefa $ARGUMENTS; else echo "roteador: bin/roteador ausente" >&2; fi`

Mostre ao usuário a saída acima, sem comentar nem executar mais nada.
