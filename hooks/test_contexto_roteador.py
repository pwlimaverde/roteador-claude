"""Regressão do texto injetado pelo roteador (sem Jev, sem rede, sem estado).

Cobre a regra de que, no modo `on`, a sessão principal é só coordenadora em
TODA decisão (nível, skill, entregável, continuação e falha do Jev), e de que
o modo `skills`, que não delega, não recebe essa regra.

Testa só `contexto_para_claude`, função pura: não lê nem grava
`.claude/roteador/*`. Roda no CI, no job `agent-config` do `ci.yml`, com os
demais testes dos ganchos: `python3 -m unittest discover -s .claude/hooks -p
'test_*.py'` (a partir de `smart-agent-config/`). Avulso:
`python3 .claude/hooks/test_contexto_roteador.py` (o arquivo chama
`unittest.main()`); com `-m unittest` e caminho, o nome do módulo começaria por
`.` e o import falharia.
"""

from __future__ import annotations

import itertools
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import apoio_testes  # noqa: E402,F401 - isola caminhos e estado; antes dos módulos
import roteador as r  # noqa: E402

NIVEIS = {"simples": "haiku", "rotina": "sonnet", "dificil": "opus"}


def decisoes():
    """Todas as combinações relevantes de decisão do modo `on`."""
    for (nivel, modelo), skill, texto, retomar, falha in itertools.product(
        NIVEIS.items(), (None, "bug-investigation"), (True, False), (True, False), (None, "timeout")
    ):
        d = {
            "nivel_final": nivel,
            "modelo": modelo,
            "especialista": "general-purpose",
            "skill": skill,
            "entregavel_texto": texto,
            "retomar": retomar,
        }
        if falha:
            d["falha"] = falha
        yield d


class ContextoModoOn(unittest.TestCase):
    def test_regra_do_coordenador_em_toda_decisao(self):
        for d in decisoes():
            with self.subTest(d=d):
                texto = r.contexto_para_claude("on", d, False)
                self.assertIn(r.REGRA_COORDENADOR, texto)
                # A regra vem antes da instrução de delegação.
                self.assertLess(texto.index(r.REGRA_COORDENADOR), texto.index("Delegue ao subagente"))
                self.assertIn(f"`model: {d['modelo']}`", texto)
                self.assertIn(r.REGRA_AUTONOMIA, texto)

    def test_regras_existentes_mantidas(self):
        d = {"nivel_final": "dificil", "modelo": "opus", "especialista": "x",
             "skill": "code-review", "entregavel_texto": False, "retomar": True}
        texto = r.contexto_para_claude("on", d, False)
        for trecho in ("LITERAL", "SendMessage", "2 cobranças", "limite de", "code-review/SKILL.md"):
            self.assertIn(trecho, texto)

    def test_regra_proibe_resposta_direta(self):
        for trecho in ("SÓ coordenadora", "não responda", "inclusive pergunta curta",
                       "não o repasse ao subagente"):
            self.assertIn(trecho, r.REGRA_COORDENADOR)


class ContextoModoSkills(unittest.TestCase):
    def test_skills_nao_recebe_regra_do_coordenador(self):
        for d in decisoes():
            for ja in (True, False):
                with self.subTest(d=d, ja=ja):
                    texto = r.contexto_para_claude("skills", d, ja)
                    self.assertNotIn(r.REGRA_COORDENADOR, texto)
                    self.assertIn(r.REGRA_AUTONOMIA, texto)


class Fase1RetomadaComDespacho(unittest.TestCase):
    """Defeito 1 do plano 49: a retomada herdava a última decisão roteada da sessão."""

    import json as _json

    CONFIG = _json.loads(r.ARQ_CONFIG.read_text(encoding="utf-8"))
    ANTERIOR = {"nivel_final": "rotina", "especialista": "Documentation Writer", "skill": "documentation",
                "entregavel_texto": True, "horario": "2026-12-22T18:17:42+00:00"}

    def test_despacho_vence_a_ultima_decisao(self):
        despacho = {"subagent_type": "Backend Specialist", "model": "opus", "agent_id": "a2"}
        d = r.decisao_de_continuidade(self.CONFIG, self.ANTERIOR, despacho)
        self.assertEqual(d["especialista"], "Backend Specialist")
        self.assertEqual((d["nivel_final"], d["modelo"]), ("dificil", "opus"))
        self.assertEqual(d["herdou_de"], "despacho")
        self.assertEqual(d["despacho_agent_id"], "a2")
        self.assertIn("`Backend Specialist`", r.contexto_de_continuidade("on", d))

    def test_despacho_sem_modelo_herda_o_nivel_anterior(self):
        d = r.decisao_de_continuidade(self.CONFIG, self.ANTERIOR, {"subagent_type": "Bug Fixer"})
        self.assertEqual((d["especialista"], d["nivel_final"]), ("Bug Fixer", "rotina"))

    def test_sem_despacho_segue_como_antes(self):
        d = r.decisao_de_continuidade(self.CONFIG, self.ANTERIOR, None)
        self.assertEqual(d["especialista"], "Documentation Writer")

    def test_processar_le_o_despacho_do_estado_da_continuidade(self):
        import json
        import os
        import tempfile
        from unittest import mock

        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            (base / "cont").mkdir()
            (base / "cont" / "estado.json").write_text(json.dumps({"sessoes": {"orig": {
                "limite": {"despacho": {"subagent_type": "Backend Specialist", "model": "opus"}}}}}),
                encoding="utf-8")
            (base / "estado").mkdir()
            (base / "estado" / "modo").write_text("on\n", encoding="utf-8")
            with mock.patch.object(r, "ARQ_MODO", base / "estado" / "modo"), \
                    mock.patch.object(r, "ARQ_LOG", base / "estado" / "decisoes.jsonl"), \
                    mock.patch.dict(os.environ, {"ROTEADOR_CONTINUIDADE_DIR": str(base / "cont"),
                                                 "ROTEADOR_CONTINUIDADE_ORIGEM": "orig"}):
                registro, contexto = r.processar({"prompt": "[continuidade] Retomada", "session_id": "fork"},
                                                 self.CONFIG)
        self.assertEqual(registro["especialista"], "Backend Specialist")
        self.assertEqual(registro["herdou_de"], "despacho")


if __name__ == "__main__":
    unittest.main()
