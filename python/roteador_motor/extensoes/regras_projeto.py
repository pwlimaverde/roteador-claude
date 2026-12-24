"""Extensão `regras_projeto`: texto das regras do dono vem de arquivo do projeto."""

from __future__ import annotations

from pathlib import Path

from .base import Extensao


class RegrasProjeto(Extensao):
    nome = "regras_projeto"

    def texto(self, config: dict, base: Path, padrao: str) -> str:
        """`regras.arquivo` (relativo a `base`), senão `padrao`; vazio com a extensão desligada."""
        if not self.ativa(config):
            return ""
        nome = (config.get("regras") or {}).get("arquivo")
        if nome:
            try:
                texto = (base / nome).read_text(encoding="utf-8").strip()
                if texto:
                    return texto
            except OSError:
                pass
        return padrao
