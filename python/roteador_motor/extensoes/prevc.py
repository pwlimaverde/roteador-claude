"""Extensão `prevc`: fase ativa do workflow do dotcontext → skill da fase."""

from __future__ import annotations

import re
from pathlib import Path

from .base import Extensao


def fase_ativa(arquivo_status: Path) -> str | None:
    """Fase PREVC em andamento, lida do `status.yaml` do dotcontext (None se nenhuma)."""
    try:
        texto = arquivo_status.read_text(encoding="utf-8")
    except OSError:
        return None
    m = re.search(r"^\s*current_phase:\s*([PREVC])\b", texto, re.M)
    if not m:
        return None
    fase = m.group(1)
    bloco = re.search(rf"^\s{{2}}{fase}:\s*\n((?:\s{{4}}.*\n?)+)", texto, re.M)
    status = re.search(r"status:\s*([\w-]+)", bloco.group(1)) if bloco else None
    if status and status.group(1).startswith(("completed", "filled", "skipped")):
        return None
    return fase


class Prevc(Extensao):
    nome = "prevc"

    def skill_da_fase(self, config: dict, arquivo_status: Path) -> tuple[str | None, str | None]:
        """(fase, skill da fase) ou (None, None) com a extensão desligada ou sem fase."""
        if not self.ativa(config):
            return None, None
        fase = fase_ativa(arquivo_status)
        return fase, (config.get("fase_para_skill") or {}).get(fase) if fase else None
