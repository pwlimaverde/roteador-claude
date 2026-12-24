"""Portas: contratos entre a aplicação e o mundo de fora (plano 49, 4.1 e 4.2).

`Protocol` do Python (estrutural): um adaptador cumpre a porta por ter os
métodos, sem herdar. Em Rust cada porta vira um `trait` com a mesma forma.
"""

from __future__ import annotations

from contextlib import AbstractContextManager
from datetime import datetime
from pathlib import Path
from typing import Any, Protocol, runtime_checkable


class FalhaClassificador(Exception):
    """Falha do classificador com um código curto, nunca o corpo da resposta.

    Códigos: `chave_ausente`, `timeout`, `http_<status>`, `rede_<tipo>`, `resposta_invalida`.
    """

    def __init__(self, motivo: str):
        super().__init__(motivo)
        self.motivo = motivo


@runtime_checkable
class Classificador(Protocol):
    def classificar(self, estado: dict, perguntas: dict) -> tuple[dict, int]:
        """Respostas por pergunta e o tempo em ms; `FalhaClassificador` em erro."""


@runtime_checkable
class Armazem(Protocol):
    def trava(self, caminho: Path, espera_s: float) -> AbstractContextManager[None]: ...
    def ler_json(self, caminho: Path) -> Any: ...
    def gravar_json(self, caminho: Path, dados: Any) -> None: ...


@runtime_checkable
class Catalogo(Protocol):
    def skills(self) -> dict[str, str]:
        """Nome → descrição das skills."""

    def especialistas(self) -> dict[str, str]:
        """Nome → descrição dos agentes especialistas."""

    def assinatura(self) -> str:
        """Muda quando algum arquivo do catálogo muda (chave do cache)."""


@runtime_checkable
class Executor(Protocol):
    def retomar(self, sessao: str, fork: bool, instrucao: str) -> int:
        """Retoma a sessão com `claude -p`; devolve o código de saída."""


@runtime_checkable
class Agendador(Protocol):
    nome: str

    def arquivos(self, executavel: list[str], ambiente: dict[str, str], intervalo_min: int) -> dict[str, str]:
        """Nome do arquivo → conteúdo (unit, crontab ou XML da tarefa)."""

    def comandos_ativar(self, destino: Path) -> list[list[str]]:
        """Comandos para ativar o agendamento depois de gravar os arquivos."""


@runtime_checkable
class Notificador(Protocol):
    def avisar(self, texto: str) -> None: ...


@runtime_checkable
class Relogio(Protocol):
    def agora(self) -> datetime: ...


@runtime_checkable
class FonteDeReset(Protocol):
    def horario_de_reset(self, texto: str, agora: datetime) -> datetime | None: ...
