---
description: "Liga, desliga ou mostra o roteador (on | skills | off | status)"
disable-model-invocation: true
argument-hint: on | skills | off | status
allowed-tools: Bash(${CLAUDE_PLUGIN_ROOT}/bin/roteador:*)
---

!`if [ -x "${CLAUDE_PLUGIN_ROOT}/bin/roteador" ]; then "${CLAUDE_PLUGIN_ROOT}/bin/roteador" modo $ARGUMENTS; else echo "roteador: bin/roteador ausente" >&2; fi`

Mostre ao usuário a saída acima, sem comentar nem executar mais nada.
