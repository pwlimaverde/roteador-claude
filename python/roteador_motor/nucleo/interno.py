"""Mensagens que não são pedido do dono (N3 do plano 49: um lugar só).

O Claude Code entrega como "prompt" o retorno de subagente, a notificação de
tarefa e a mensagem de outra sessão; a continuidade manda a retomada com a
marca `[continuidade]`. Nenhum deles cria tarefa nem muda o estado da sessão.
"""

from __future__ import annotations

# Prefixo da instrução que a continuidade manda ao retomar uma sessão parada.
MARCA_CONTINUIDADE = "[continuidade]"

# Início do "prompt" que o Claude Code entrega sem ser pedido do usuário.
PREFIXOS_RETORNO_INTERNO = (
    "<agent-message",
    "<task-notification",
    "[Subagent hand-back]",
    "<cross-session-message",
)


def tipo_interno(prompt: str | None) -> str | None:
    """`"retorno_interno"`, `"continuidade"` ou None (pedido do dono)."""
    texto = (prompt or "").lstrip()
    if texto.startswith(PREFIXOS_RETORNO_INTERNO):
        return "retorno_interno"
    if texto.startswith(MARCA_CONTINUIDADE):
        return "continuidade"
    return None


def eh_retorno_interno(prompt: str | None) -> bool:
    return tipo_interno(prompt) == "retorno_interno"
