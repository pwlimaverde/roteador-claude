"""Testes da política do roteador (`roteador.py`) sem Jev, sem rede e sem estado real.

Cobre a retomada `[continuidade]` (plano 41 §12.4): não chama o Jev, herda a
última decisão da sessão sem limite de janela e manda rodar `execucao.py
verificar` antes de agir. O log e o status vão para um diretório temporário.
"""

from __future__ import annotations

import json
import os
import sys
import tempfile
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import apoio_testes  # noqa: E402,F401 - isola caminhos e estado; antes dos módulos
import roteador as r  # noqa: E402

CONFIG = json.loads(r.ARQ_CONFIG.read_text(encoding="utf-8"))


class ComEstadoTemporario(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        base = Path(self._tmp.name)
        self._patches = [
            mock.patch.object(r, "DIR_ESTADO", base),
            mock.patch.object(r, "ARQ_LOG", base / "decisoes.jsonl"),
            mock.patch.object(r, "ARQ_MODO", base / "modo"),
            mock.patch.object(r, "ARQ_STATUS", base / "status.txt"),
            mock.patch.object(r, "ARQ_CATALOGO", base / "catalogo.json"),
            mock.patch.object(r, "ARQ_WORKFLOW", base / "status.yaml"),
            mock.patch.object(r, "DIR_SESSOES", base / "sessoes"),
            mock.patch.object(r, "TRAVA_SESSOES", base / "sessoes.lock"),
            mock.patch.object(r.tarefas, "DIR_TAREFAS", base / "tarefas"),
            mock.patch.dict(os.environ, {"TYPESAFE_API_KEY": "teste"}),
        ]
        for p in self._patches:
            p.start()
        os.environ.pop("ROTEADOR_CONTINUIDADE_ORIGEM", None)

    def tearDown(self):
        for p in reversed(self._patches):
            p.stop()
        self._tmp.cleanup()

    def modo(self, valor: str):
        r.ARQ_MODO.write_text(valor + "\n", encoding="utf-8")

    def gravar_decisao(self, session_id: str, horas_atras: float, **campos):
        quando = datetime.now(timezone.utc) - timedelta(hours=horas_atras)
        d = {"horario": quando.isoformat(timespec="seconds"), "session_id": session_id, "modo": "on"}
        d.update(campos)
        with r.ARQ_LOG.open("a", encoding="utf-8") as arq:
            arq.write(json.dumps(d, ensure_ascii=False) + "\n")


class Continuidade(ComEstadoTemporario):
    ANTERIOR = {
        "nivel_final": "dificil",
        "especialista": "Backend Specialist",
        "skill": "bug-investigation",
        "entregavel_texto": False,
    }

    def processar(self, prompt: str, session_id: str = "s1"):
        with mock.patch.object(r, "consultar_jev", side_effect=AssertionError("não pode chamar o Jev")):
            return r.processar({"prompt": prompt, "session_id": session_id}, CONFIG)

    def test_nao_chama_jev_e_herda_depois_da_janela(self):
        self.modo("on")
        # 5 h atrás: bem além da janela de 120 min da continuação comum.
        self.gravar_decisao("s1", 5, **self.ANTERIOR)
        registro, contexto = self.processar("[continuidade] Retomada automática: ...")
        self.assertEqual(registro["atalho"], "continuidade")
        self.assertEqual(registro["especialista"], "Backend Specialist")
        self.assertEqual(registro["nivel_final"], "dificil")
        self.assertEqual(registro["modelo"], "opus")
        self.assertEqual(registro["skill"], "bug-investigation")
        self.assertTrue(registro["retomar"])
        self.assertIn(r.INSTRUCAO_RETOMADA, contexto)
        self.assertIn("execucao.py verificar", contexto)
        self.assertIn(r.REGRA_COORDENADOR, contexto)
        self.assertIn("SendMessage", contexto)

    def test_sessao_bifurcada_herda_da_origem(self):
        self.modo("on")
        self.gravar_decisao("original", 3, **self.ANTERIOR)
        with mock.patch.dict(os.environ, {"ROTEADOR_CONTINUIDADE_ORIGEM": "original"}):
            registro, _ = self.processar("[continuidade] x", session_id="bifurcada")
        self.assertEqual(registro["especialista"], "Backend Specialist")
        self.assertIsNotNone(registro["herdou_de"])

    def test_pula_atalhos_sem_nivel(self):
        self.modo("on")
        self.gravar_decisao("s1", 6, **self.ANTERIOR)
        self.gravar_decisao("s1", 5, atalho="direto")  # `>>` depois da tarefa
        registro, _ = self.processar("[continuidade] x")
        self.assertEqual(registro["especialista"], "Backend Specialist")

    def test_sem_decisao_anterior_usa_nivel_de_falha(self):
        self.modo("on")
        registro, contexto = self.processar("[continuidade] x", session_id="nova")
        self.assertEqual(registro["nivel_final"], CONFIG["nivel_em_falha"])
        self.assertEqual(registro["especialista"], "general-purpose")
        self.assertIsNone(registro["skill"])
        self.assertIn(r.INSTRUCAO_RETOMADA, contexto)

    def test_modo_skills_sem_regra_do_coordenador(self):
        self.modo("skills")
        self.gravar_decisao("s1", 4, **self.ANTERIOR)
        registro, contexto = self.processar("[continuidade] x")
        self.assertNotIn(r.REGRA_COORDENADOR, contexto)
        self.assertIn(r.INSTRUCAO_RETOMADA, contexto)
        self.assertIn(r.REGRA_AUTONOMIA, contexto)
        self.assertIn(".context/skills/bug-investigation/SKILL.md", contexto)

    def test_modo_off_nao_injeta(self):
        self.modo("off")
        registro, contexto = self.processar("[continuidade] x")
        self.assertEqual(registro["atalho"], "off")
        self.assertEqual(contexto, "")

    def test_mensagem_comum_ainda_consulta_o_jev(self):
        self.modo("skills")
        respostas = {"skill": {"choice": "nenhuma", "probabilities": {"nenhuma": 1.0}, "confidence": 0.9}}
        with mock.patch.object(r, "consultar_jev", return_value=(respostas, 10)) as jev:
            registro, _ = r.processar({"prompt": "explica o que é RLS", "session_id": "s1"}, CONFIG)
        jev.assert_called_once()
        self.assertIsNone(registro["atalho"])

    def test_status_da_retomada(self):
        d = r.decisao_de_continuidade(CONFIG, self.ANTERIOR) | {"atalho": "continuidade"}
        texto = r.texto_status(CONFIG, d, "on")
        self.assertIn("retomada [continuidade]", texto)
        self.assertIn("Backend Specialist", texto)

    def test_retorno_interno_nao_sobrescreve_status(self):
        r.ARQ_STATUS.write_text("[VPS]   roteador: difícil → Bug Fixer (Opus)\n", encoding="utf-8")
        entrada = json.dumps({"prompt": "<task-notification>x</task-notification>", "session_id": "s1"})
        with mock.patch.object(sys, "stdin") as stdin, mock.patch.object(sys, "argv", ["roteador.py"]), \
                mock.patch.object(sys, "stdout"):
            stdin.buffer.read.return_value = entrada.encode()
            self.assertEqual(r.main(), 0)
        self.assertIn("Bug Fixer", r.ARQ_STATUS.read_text(encoding="utf-8"))

    def test_marca_igual_a_do_continuidade(self):
        import continuidade

        self.assertEqual(r.MARCA_CONTINUIDADE, continuidade.MARCA)


class Gatilhos(unittest.TestCase):
    """Gatilho curto só como palavra inteira; longo como início de palavra (F1)."""

    PROBS_PR = {"code-review": 0.4, "pr-review": 0.35, "nenhuma": 0.25}
    PROBS_REF = {"code-review": 0.4, "refactoring": 0.35, "nenhuma": 0.25}

    def test_pr_nao_casa_com_prod_nem_problema(self):
        for texto in ("revisa o problema no prod", "processar a fila", "compra de produto"):
            with self.subTest(texto=texto):
                skill, aplicou = r._resolver_par(CONFIG, self.PROBS_PR, texto)
                self.assertTrue(aplicou)
                self.assertEqual(skill, "code-review")

    def test_pr_como_palavra_ativa_pr_review(self):
        for texto in ("revisa o PR 42", "olha esse pr.", "review do pull request"):
            with self.subTest(texto=texto):
                skill, _ = r._resolver_par(CONFIG, self.PROBS_PR, texto)
                self.assertEqual(skill, "pr-review")

    def test_prefixo_longo_no_inicio_da_palavra(self):
        self.assertEqual(r._resolver_par(CONFIG, self.PROBS_REF, "refatorar o handler")[0], "refactoring")
        self.assertTrue(r.tem_gatilho("Refatoração do módulo", ["refator"]))
        self.assertFalse(r.tem_gatilho("o pré-refatorado", ["xrefator"]))
        self.assertFalse(r.tem_gatilho("cargo-nextest", ["argo"]))


def respostas(skill=None, esp=None, conf_esp=0.0, cont=None):
    resp = {"nivel": {"choice": "rotina", "confidence": 0.9}, "risco": {"noul": 0.1}}
    if skill:
        resp["skill"] = {"choice": skill, "probabilities": {skill: 0.9, "nenhuma": 0.1}, "confidence": 0.9}
    if esp:
        resp["especialista"] = {"choice": esp, "confidence": conf_esp}
    if cont is not None:
        resp["continuacao"] = {"noul": cont}
    return resp


ANTERIOR = {"nivel_final": "rotina", "especialista": "Backend Specialist", "skill": "bug-investigation",
            "mensagem": "x", "horario": "2026-12-06T00:00:00+00:00"}


class Especialista(unittest.TestCase):
    def decidir(self, resp, anterior=None):
        return r.decidir(CONFIG, resp, texto="x", anterior=anterior)

    def test_general_purpose_segue_a_skill(self):
        d = self.decidir(respostas("bug-investigation", "general-purpose", 0.9))
        self.assertEqual(d["especialista"], "Bug Fixer")
        self.assertEqual(d["especialista_motivo"], "skill")

    def test_jev_baixa_confianca_segue_a_skill(self):
        d = self.decidir(respostas("security-audit", "Devops Specialist", 0.3))
        self.assertEqual(d["especialista"], "Security Auditor")

    def test_jev_especifico_e_mantido(self):
        d = self.decidir(respostas("bug-investigation", "Devops Specialist", 0.6))
        self.assertEqual(d["especialista"], "Devops Specialist")
        self.assertEqual(d["especialista_motivo"], "jev")

    def test_sem_skill_e_sem_jev_fica_general_purpose(self):
        d = self.decidir(respostas(None, "Devops Specialist", 0.2))
        self.assertEqual(d["especialista"], "general-purpose")
        self.assertEqual(d["especialista_motivo"], "fallback")

    def test_continuacao_herda(self):
        d = self.decidir(respostas(None, "Database Specialist", 0.7, cont=0.9), ANTERIOR)
        self.assertEqual(d["especialista"], "Backend Specialist")
        self.assertEqual(d["especialista_motivo"], "continuacao")

    def test_continuacao_troca_com_confianca_alta(self):
        d = self.decidir(respostas(None, "Database Specialist", 0.85, cont=0.9), ANTERIOR)
        self.assertEqual(d["especialista"], "Database Specialist")
        self.assertEqual(d["especialista_motivo"], "jev")

    def test_regra_autonomia_cita_o_caminho_da_code_review(self):
        self.assertIn(".context/skills/code-review/SKILL.md", r.REGRA_AUTONOMIA)
        self.assertIn("/code-review` nativa", r.REGRA_AUTONOMIA)


class EntregaContinua(ComEstadoTemporario):
    def test_anexa_quando_entregavel_e_codigo(self):
        registro = {}
        with mock.patch.object(r, "execucao_em_andamento", return_value=False):
            texto = r.anexar_entrega_continua("ctx", {"entregavel_texto": False}, registro)
        self.assertIn(".context/skills/entrega-continua/SKILL.md", texto)
        self.assertTrue(registro["entrega_continua"])

    def test_nao_anexa_para_texto_sem_execucao(self):
        for entregavel in (True, None):
            with self.subTest(entregavel=entregavel), \
                    mock.patch.object(r, "execucao_em_andamento", return_value=False):
                self.assertEqual(r.anexar_entrega_continua("ctx", {"entregavel_texto": entregavel}, {}), "ctx")

    def test_anexa_com_execucao_em_andamento(self):
        with mock.patch.object(r, "execucao_em_andamento", return_value=True):
            texto = r.anexar_entrega_continua("", {"entregavel_texto": None}, {})
        self.assertEqual(texto, r.LINHA_ENTREGA_CONTINUA)

    def test_execucao_em_andamento_le_o_estado(self):
        import execucao

        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(execucao, "DIR_EXECUCAO", Path(tmp)):
            self.assertFalse(r.execucao_em_andamento())
            estado, _ = execucao.iniciar("x", "p", "feature/x")
            self.assertTrue(r.execucao_em_andamento())
            execucao.aplicar_passo(estado, "relatorio")  # aguardando_dono: fora do pipeline
            execucao.gravar(estado)
            self.assertFalse(r.execucao_em_andamento())

    def test_processar_modo_on_anexa(self):
        self.modo("on")
        resp = respostas("bug-investigation", "Bug Fixer", 0.9)
        resp["entregavel_texto"] = {"noul": 0.1}
        with mock.patch.object(r, "consultar_jev", return_value=(resp, 10)), \
                mock.patch.object(r, "execucao_em_andamento", return_value=False):
            registro, contexto = r.processar({"prompt": "corrige o bug do worker", "session_id": "s9"}, CONFIG)
        # Com `regras.no_inicio`, a parte fixa está no início da sessão e a linha é curta.
        self.assertIn(r.LINHA_ENTREGA_CURTA, contexto)
        self.assertTrue(registro["entrega_continua"])


class Fase1StubEGancho(ComEstadoTemporario):
    """Defeitos 8 e 5 do plano 49."""

    RESPOSTAS = {"skill": {"choice": "nenhuma", "confidence": 0.9, "probabilities": {"nenhuma": 0.9}}}

    def test_stub_citado_no_meio_e_roteado(self):
        self.modo("skills")
        with mock.patch.object(r, "consultar_jev", return_value=(self.RESPOSTAS, 10)) as jev:
            registro, _ = r.processar(
                {"prompt": "o arquivo tem o marcador stub-skill:code-review, por que?", "session_id": "s1"},
                CONFIG,
            )
        jev.assert_called_once()
        self.assertNotEqual(registro.get("atalho"), "comando")

    def test_stub_no_inicio_vira_comando(self):
        self.modo("skills")
        prompt = (
            "<!-- gerado por .claude/hooks/gerar_stubs_skills.py; não editar -->\n"
            "<!-- stub-skill:code-review -->\n\nLeia e siga a skill..."
        )
        with mock.patch.object(r, "consultar_jev", side_effect=AssertionError("não pode chamar o Jev")):
            registro, contexto = r.processar({"prompt": prompt, "session_id": "s1"}, CONFIG)
        self.assertEqual(registro["atalho"], "comando")
        self.assertEqual(registro["skill"], "code-review")
        self.assertEqual(contexto, "")

    def _rodar_gancho(self, entrada: bytes | None):
        import subprocess

        return subprocess.run(
            [sys.executable, "-I", str(Path(r.__file__))],
            input=entrada,
            stdin=subprocess.DEVNULL if entrada is None else None,
            capture_output=True,
            env=dict(os.environ, ROTEADOR_ESTADO=str(r.DIR_ESTADO), TYPESAFE_API_KEY=""),
            timeout=30,
            check=False,
        )

    def test_chamada_sem_stdin_nao_grava(self):
        proc = self._rodar_gancho(None)
        self.assertEqual(proc.returncode, 0)
        self.assertEqual(proc.stdout, b"")
        self.assertIn(b"uso:", proc.stderr)
        self.assertFalse(r.ARQ_LOG.exists())

    def test_outro_evento_nao_grava(self):
        proc = self._rodar_gancho(json.dumps({"hook_event_name": "Stop", "session_id": "s1"}).encode())
        self.assertEqual((proc.returncode, proc.stdout), (0, b""))
        self.assertFalse(r.ARQ_LOG.exists())

    def test_evento_user_prompt_submit_grava(self):
        self.modo("off")
        entrada = {"hook_event_name": "UserPromptSubmit", "session_id": "s1", "prompt": "oi"}
        proc = self._rodar_gancho(json.dumps(entrada).encode())
        self.assertEqual(proc.returncode, 0)
        linha = json.loads(r.ARQ_LOG.read_text(encoding="utf-8").splitlines()[-1])
        self.assertEqual((linha["atalho"], linha["session_id"]), ("off", "s1"))


if __name__ == "__main__":
    unittest.main()
