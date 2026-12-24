"""Classificador com respostas gravadas em arquivo (porta `Classificador`).

Para o corpus de contrato e a paridade Python × Rust: nenhum teste chama o
classificador de verdade (plano 49, seção 9). O arquivo (`ROTEADOR_RESPOSTAS`)
tem `{"respostas": {...}}` ou `{"falha": "<código>"}`. Só vale com
`ROTEADOR_CLASSIFICADOR=gravado` no ambiente: nunca é escolhido pela configuração.
"""

from __future__ import annotations

import json
import os
from pathlib import Path

from roteador_motor.portas import FalhaClassificador


class ClassificadorGravado:
    def __init__(self, arquivo: str | None = None):
        self.arquivo = Path(arquivo or os.environ.get("ROTEADOR_RESPOSTAS") or "")

    def classificar(self, estado: dict, perguntas: dict) -> tuple[dict, int]:
        try:
            dados = json.loads(self.arquivo.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            raise FalhaClassificador("resposta_invalida") from None
        if dados.get("falha"):
            raise FalhaClassificador(str(dados["falha"]))
        respostas = dados.get("respostas") or {}
        # Só as perguntas feitas: o classificador real não responde o que não foi perguntado.
        return {k: v for k, v in respostas.items() if k in perguntas}, 0
