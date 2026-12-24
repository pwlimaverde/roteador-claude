"""Extensão `execucao`: pipeline git/CI/deploy do projeto (o `execucao.py` dos ganchos).

É a parte mais acoplada ao projeto de origem (plano 49, 5.4); aqui fica só a
consulta que o roteador faz. O comando segue em `hooks/execucao.py`.
"""

from __future__ import annotations

from .base import Extensao


class Execucao(Extensao):
    nome = "execucao"

    def em_andamento(self, config: dict) -> bool:
        """Há execução ponta a ponta ativa? (False com a extensão desligada ou sem o módulo)."""
        if not self.ativa(config):
            return False
        try:
            import execucao  # módulo dos ganchos, já no sys.path da aplicação

            return bool(execucao.ativas())
        except Exception:  # noqa: BLE001 - o gancho não pode falhar por causa disso
            return False
