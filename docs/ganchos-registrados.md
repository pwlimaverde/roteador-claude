# Ganchos registrados hoje (referência, 2026-12-24)

Como o roteador está ligado no Claude Code no VPS antes da extração. Só a chave `hooks`
e o `statusLine`; nenhuma outra configuração foi copiada. O `PreToolUse` dos guardrails
foi omitido porque os guardrails ficaram no monorepo.

## Settings do projeto (`smart-agent-config/.claude/settings.json`)

```json
{
  "hooks": {
    "CwdChanged": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "python3",
            "args": [
              "${CLAUDE_PROJECT_DIR}/.claude/hooks/continuidade.py"
            ],
            "timeout": 15
          }
        ]
      }
    ],
    "FileChanged": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "python3",
            "args": [
              "${CLAUDE_PROJECT_DIR}/.claude/hooks/continuidade.py"
            ],
            "asyncRewake": true,
            "timeout": 15
          }
        ]
      }
    ]
  },
  "statusLine": {
    "type": "command",
    "command": "cat \"${CLAUDE_PROJECT_DIR:-.}/.claude/roteador/status.txt\" 2>/dev/null || echo 'roteador: sem status'; cat \"${ROTEADOR_CONTINUIDADE_DIR:-${CLAUDE_CONFIG_DIR:-$HOME/.claude}/roteador-continuidade}/status.txt\" 2>/dev/null; true",
    "padding": 0
  }
}
```

## Settings global da máquina (`~/.claude/settings.json`), só `hooks`

```json
{
  "hooks": {
    "UserPromptSubmit": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "python3",
            "args": [
              "${CLAUDE_PROJECT_DIR}/.claude/hooks/roteador.py"
            ],
            "timeout": 8
          }
        ]
      },
      {
        "hooks": [
          {
            "type": "command",
            "command": "python3",
            "args": [
              "/opt/smartcore/ops/smart-core-assistant-v2/smart-agent-config/.claude/hooks/continuidade.py"
            ],
            "timeout": 10
          }
        ]
      }
    ],
    "SessionStart": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "python3",
            "args": [
              "/opt/smartcore/ops/smart-core-assistant-v2/smart-agent-config/.claude/hooks/continuidade.py"
            ],
            "timeout": 10
          }
        ]
      }
    ],
    "Stop": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "python3",
            "args": [
              "/opt/smartcore/ops/smart-core-assistant-v2/smart-agent-config/.claude/hooks/continuidade.py"
            ],
            "timeout": 10
          }
        ]
      }
    ],
    "StopFailure": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "python3",
            "args": [
              "/opt/smartcore/ops/smart-core-assistant-v2/smart-agent-config/.claude/hooks/continuidade.py"
            ],
            "timeout": 10
          }
        ]
      }
    ],
    "Notification": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "python3",
            "args": [
              "/opt/smartcore/ops/smart-core-assistant-v2/smart-agent-config/.claude/hooks/continuidade.py"
            ],
            "timeout": 10
          }
        ],
        "matcher": "quota_auto_resume_fired"
      }
    ]
  }
}
```

Defeitos ligados a este registro: N1 e 11 do plano 49 (seção 2).
