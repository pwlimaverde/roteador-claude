"""Classificador sem rede (porta `Classificador`).

Para projetos sem chave, máquina offline ou testes: não responde nada, e a
política decide só pelos atalhos (`#nivel`, `$skill`, `@T-…`) e pelos padrões
(nível `rotina`, especialista `general-purpose`, sem skill). Diferente da falha
do Jev, não marca `falha` na decisão: é o modo escolhido pelo projeto.
"""

from __future__ import annotations


class ClassificadorRegras:
    def __init__(self, config: dict | None = None):
        self.config = config or {}

    def classificar(self, estado: dict, perguntas: dict) -> tuple[dict, int]:
        return {}, 0
