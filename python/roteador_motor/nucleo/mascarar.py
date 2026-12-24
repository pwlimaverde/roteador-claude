"""Regras de segredo: o que parece credencial vira um rótulo antes de sair da máquina.

Usado no log, no estado (pedido e título da tarefa) e em tudo que vai ao
classificador. Puro: só `re`.
"""

from __future__ import annotations

import re

PADROES_SEGREDO = [
    (re.compile(r"-----BEGIN[\s\S]*?-----END[^-]*-----"), "<chave-pem>"),
    (
        re.compile(r"\b(?:postgres(?:ql)?|redis|rediss|mysql|mongodb(?:\+srv)?|amqp)://\S+", re.I),
        "<url-banco>",
    ),
    (re.compile(r"\bhttps?://[^\s/@]+:[^\s/@]+@\S+", re.I), "<url-com-credencial>"),
    (
        re.compile(r"\b(?:sk-|ghp_|gho_|ghs_|github_pat_|xox[abp]-|AKIA)[A-Za-z0-9_\-]{10,}"),
        "<token>",
    ),
    # Só `chave=valor`/`chave: valor`: "trocar a senha do usuário" fica intacto.
    (
        re.compile(r"(?i)\b(api[_-]?key|token|secret|senha|password|passwd)\s*[:=]\s*\S+"),
        r"\1=<segredo>",
    ),
    (re.compile(r"(?i)\bbearer\s+\S+"), "Bearer <segredo>"),
    (re.compile(r"\b[\w.+-]+@[\w-]+(?:\.[\w-]+)+\b"), "<usuario@host>"),
    (re.compile(r"\b\d{1,3}(?:\.\d{1,3}){3}(?::\d+)?\b"), "<ip>"),
    (re.compile(r"\b[A-Za-z0-9_\-]{40,}\b"), "<valor-longo>"),
]


def mascarar(texto: str) -> str:
    """Remove o que parece segredo antes de sair da máquina ou ir para o log."""
    for padrao, troca in PADROES_SEGREDO:
        texto = padrao.sub(troca, texto)
    return texto
