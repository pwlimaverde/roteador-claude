"""Interface fixa das extensões (plano 49, 4.1).

Uma extensão recebe o contexto da mensagem e devolve linhas de contexto ou
ajustes; não lê nem escreve o estado interno do roteador. Liga e desliga por
projeto em `extensoes.<nome>.ativa`.
"""

from __future__ import annotations

from roteador_motor.nucleo.config import extensao_ativa


class Extensao:
    nome = ""

    def ativa(self, config: dict) -> bool:
        return extensao_ativa(config, self.nome)

    def ao_decidir(self, contexto: dict) -> list[str]:
        """Linhas a acrescentar ao contexto da mensagem (padrão: nenhuma)."""
        return []

    def ao_retomar(self, contexto: dict) -> list[str]:
        """Linhas a acrescentar ao contexto da retomada (padrão: nenhuma)."""
        return []
