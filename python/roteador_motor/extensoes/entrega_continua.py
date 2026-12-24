"""Extensão `entrega_continua`: anexa a skill de entrega quando o entregável é código."""

from __future__ import annotations

from .base import Extensao

def linha_curta(skill: str) -> str:
    return (
        f"[entrega contínua] Código: siga também `.context/skills/{skill}/SKILL.md` "
        "(no modo `on`, repasse ao subagente)."
    )


def linha_completa(skill: str) -> str:
    return (
        f"[entrega contínua] Mudança de código: quem executa (no modo `on`, o subagente: repasse esta "
        f"linha) segue também `.context/skills/{skill}/SKILL.md` "
        "(pipeline até o merge na dev e o relatório de aprovação para prod, sem paradas manuais; "
        "estado de cada passo em `python3 .claude/hooks/execucao.py`)."
    )


class EntregaContinua(Extensao):
    nome = "entrega_continua"

    def skill(self, config: dict) -> str:
        return ((config.get("extensoes") or {}).get(self.nome) or {}).get("skill") or "entrega-continua"

    def linha(self, config: dict, *, entregavel_texto, em_execucao: bool, regras_no_inicio: bool,
              skill_existe: bool) -> str | None:
        """Linha a anexar, ou None (extensão desligada, skill ausente ou entregável em texto)."""
        if not self.ativa(config) or not skill_existe:
            return None
        if entregavel_texto is False or em_execucao:
            skill = self.skill(config)
            return linha_curta(skill) if regras_no_inicio else linha_completa(skill)
        return None
