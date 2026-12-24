"""Aceite da fase 3 do plano 49: identidade de tarefa (`T-AAAAMMDD-NNNN`).

Sem Jev e sem rede: as respostas do classificador são falsas. Todo o estado
(roteador, continuidade, tarefas e execuções) fica em diretório temporário.
"""

from __future__ import annotations

import json
import multiprocessing
import os
import subprocess
import sys
import tempfile
import unittest
from datetime import timedelta
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import apoio_testes  # noqa: E402,F401 - isola caminhos e estado; antes dos módulos
import continuidade as c  # noqa: E402
import execucao as e  # noqa: E402
import roteador as r  # noqa: E402
import tarefas  # noqa: E402

CONFIG = json.loads(r.ARQ_CONFIG.read_text(encoding="utf-8"))
CWD = str(apoio_testes.PROJETO)


def _criar_em_paralelo(args: tuple[str, int]) -> list[str]:
    pasta, quantas = args
    tarefas.DIR_TAREFAS = Path(pasta)
    return [tarefas.criar(f"pedido {i}", "s1")["id"] for i in range(quantas)]


class _Estado(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        base = Path(self._tmp.name)
        self.base = base
        (base / "cont").mkdir()
        self._patches = [
            mock.patch.object(r, "DIR_ESTADO", base),
            mock.patch.object(r, "ARQ_LOG", base / "decisoes.jsonl"),
            mock.patch.object(r, "ARQ_MODO", base / "modo"),
            mock.patch.object(r, "ARQ_STATUS", base / "status.txt"),
            mock.patch.object(r, "ARQ_CATALOGO", base / "catalogo.json"),
            mock.patch.object(r, "ARQ_WORKFLOW", base / "status.yaml"),
            mock.patch.object(r, "DIR_SESSOES", base / "sessoes"),
            mock.patch.object(r, "TRAVA_SESSOES", base / "sessoes.lock"),
            mock.patch.object(tarefas, "DIR_TAREFAS", base / "tarefas"),
            mock.patch.object(e, "DIR_EXECUCAO", base / "execucao"),
            mock.patch.object(c, "DIR_ESTADO", base / "cont"),
            mock.patch.object(c, "ARQ_ESTADO", base / "cont" / "estado.json"),
            mock.patch.object(c, "ARQ_LOG", base / "cont" / "log.jsonl"),
            mock.patch.object(c, "ARQ_STATUS", base / "cont" / "status.txt"),
            mock.patch.object(c, "ARQ_CONFIG_LOCAL", base / "cont" / "config.json"),
            mock.patch.object(c, "TRAVA_ESTADO", base / "cont" / "estado.lock"),
            mock.patch.object(c, "notificar"),
            mock.patch.dict(os.environ, {"ROTEADOR_CONTINUIDADE_DIR": str(base / "cont")}),
        ]
        for p in self._patches:
            p.start()
        os.environ.pop("ROTEADOR_CONTINUIDADE_ORIGEM", None)
        r.ARQ_MODO.write_text("on\n", encoding="utf-8")

    def tearDown(self):
        for p in reversed(self._patches):
            p.stop()
        self._tmp.cleanup()

    @staticmethod
    def resp(especialista: str = "Backend Specialist", nivel: str = "rotina", tarefa: str | None = None,
             conf_tarefa: float = 0.9, skill: str = "nenhuma") -> dict:
        resp = {
            "nivel": {"choice": nivel, "confidence": 0.9},
            "risco": {"noul": 0.1},
            "especialista": {"choice": especialista, "confidence": 0.9},
            "skill": {"choice": skill, "confidence": 0.9, "probabilities": {skill: 0.9}},
            "entregavel_texto": {"noul": 0.1},
        }
        if tarefa:
            resp["tarefa"] = {"choice": tarefa, "confidence": conf_tarefa}
        return resp

    def mensagem(self, prompt: str, resp: dict | None, sid: str = "s1", falha: str | None = None):
        """Como o `main` do gancho: processa e grava a sessão. Devolve (registro, contexto, perguntas)."""
        chamadas = []

        def jev(config, state, perguntas):
            chamadas.append(perguntas)
            if falha:
                raise r.FalhaJev(falha)
            return resp, 10

        with mock.patch.object(r, "consultar_jev", side_effect=jev), \
                mock.patch.object(r, "execucao_em_andamento", return_value=False):
            registro, contexto = r.processar({"prompt": prompt, "session_id": sid}, CONFIG)
        r.registrar_sessao(registro, r.texto_status(CONFIG, registro, registro["modo"]))
        return registro, contexto, (chamadas[0] if chamadas else None)


class IndiceDeTarefas(_Estado):
    def test_ids_do_dia_em_sequencia(self):
        a = tarefas.criar("implementa a fila", "s1")
        b = tarefas.criar("documenta a fila", "s1")
        dia = tarefas.agora().strftime("%Y%m%d")
        self.assertEqual((a["id"], b["id"]), (f"T-{dia}-0001", f"T-{dia}-0002"))
        self.assertTrue(all(tarefas.valido(x) for x in (a["id"], b["id"], "T-migr-minha-feature")))
        self.assertFalse(tarefas.valido("T-1-2"))

    def test_contador_sob_concorrencia(self):
        pasta = str(self.base / "concorrente")
        with multiprocessing.get_context("spawn").Pool(4) as pool:
            listas = pool.map(_criar_em_paralelo, [(pasta, 15)] * 4)
        ids = [i for lista in listas for i in lista]
        self.assertEqual(len(ids), 60)
        self.assertEqual(len(set(ids)), 60)
        indice = json.loads((Path(pasta) / "indice.json").read_text(encoding="utf-8"))
        self.assertEqual(len(indice["tarefas"]), 60)
        self.assertEqual(max(indice["contadores"].values()), 60)

    def test_pedido_mascarado_e_titulo_curto(self):
        t = tarefas.criar("token=abcdef123456 " + "x" * 200 + "\nsegunda linha", "s1")
        self.assertNotIn("abcdef123456", t["pedido"])
        self.assertLessEqual(len(t["titulo"]), tarefas.LIMITE_TITULO)

    def test_em_andamento_parada_ha_7_dias_vira_aberta(self):
        t = tarefas.criar("implementa a fila", "s1")
        depois = tarefas.agora() + timedelta(days=8)
        with mock.patch.object(tarefas, "agora", return_value=depois):
            [resumo] = tarefas.listar()
        self.assertEqual((resumo["id"], resumo["estado"]), (t["id"], "aberta"))

    def test_finais_saem_das_abertas(self):
        t = tarefas.criar("implementa a fila", "s1")
        tarefas.transicionar(t["id"], "concluida")
        self.assertEqual(tarefas.abertas("s1"), [])
        self.assertEqual(len(tarefas.listar(incluir_finais=True)), 1)


class EscolhaDaTarefa(_Estado):
    def test_continuacoes_curtas_ficam_na_tarefa_aberta(self):
        primeiro, contexto, perguntas = self.mensagem("investiga por que o worker processa a mensagem duas vezes",
                                                      self.resp(nivel="dificil"))
        tid = primeiro["tarefa_id"]
        self.assertTrue(primeiro["tarefa_nova"])
        self.assertNotIn("tarefa", perguntas)  # sem tarefa aberta, sem a pergunta
        self.assertIn(f"tarefa: {tid}", contexto)
        for curta in ("ok", "pode seguir", "commita"):
            with self.subTest(curta=curta):
                registro, _, perguntas = self.mensagem(curta, self.resp(nivel="simples", tarefa=tid))
                self.assertEqual(sorted(perguntas["tarefa"]["criteria"]), sorted([tid, "nova"]))
                self.assertEqual((registro["tarefa_id"], registro["tarefa_motivo"]), (tid, "escolha"))
                self.assertTrue(registro["retomar"])
        self.assertEqual(len(tarefas.listar()), 1)

    def test_pedido_sem_relacao_cria_tarefa_nova(self):
        primeiro, _, _ = self.mensagem("investiga o worker duplicado", self.resp())
        for resposta in (self.resp(tarefa="nova"), self.resp(tarefa=primeiro["tarefa_id"], conf_tarefa=0.5)):
            with self.subTest(resposta=resposta["tarefa"]):
                registro, _, _ = self.mensagem("troca o ícone do menu de configurações", resposta)
                self.assertNotEqual(registro["tarefa_id"], primeiro["tarefa_id"])
                self.assertEqual(registro["tarefa_motivo"], "nova")
                self.assertFalse(registro["retomar"])

    def test_atalho_forca_a_tarefa(self):
        primeiro, _, _ = self.mensagem("investiga o worker duplicado", self.resp())
        self.mensagem("troca o ícone do menu", self.resp(tarefa="nova"))
        registro, _, _ = self.mensagem(f"@{primeiro['tarefa_id']} e o teste que faltou?", self.resp())
        self.assertEqual((registro["tarefa_id"], registro["tarefa_motivo"]), (primeiro["tarefa_id"], "atalho"))
        self.assertNotIn("@T-", registro["mensagem"][len("@T-") + 20:])

    def test_direto_e_comando_nao_trocam_a_tarefa(self):
        primeiro, _, _ = self.mensagem("investiga o worker duplicado", self.resp())
        for prompt in (">> só me diz a hora", "/roteador status"):
            with self.subTest(prompt=prompt):
                registro, _, perguntas = self.mensagem(prompt, None)
                self.assertIsNone(perguntas)
                self.assertEqual(registro["tarefa_id"], primeiro["tarefa_id"])
                self.assertEqual(r.tarefa_corrente("s1"), primeiro["tarefa_id"])

    def test_falha_do_jev_fica_na_tarefa_corrente(self):
        primeiro, _, _ = self.mensagem("investiga o worker duplicado", self.resp())
        registro, _, _ = self.mensagem("e agora?", None, falha="timeout")
        self.assertEqual((registro["tarefa_id"], registro["tarefa_motivo"]), (primeiro["tarefa_id"], "falha"))

    def test_modo_antigo_continuacao_ainda_funciona(self):
        config = dict(CONFIG, tarefas={"modo": "continuacao"})
        with mock.patch.object(r, "consultar_jev", return_value=(self.resp(), 10)), \
                mock.patch.object(r, "execucao_em_andamento", return_value=False):
            registro, _ = r.processar({"prompt": "investiga o worker", "session_id": "s9"}, config)
        self.assertTrue(registro["tarefa_id"])

    def test_cli_lista_e_fecha(self):
        primeiro, _, _ = self.mensagem("investiga o worker duplicado", self.resp())
        tid = primeiro["tarefa_id"]
        ambiente = dict(os.environ, ROTEADOR_TAREFAS_DIR=str(tarefas.DIR_TAREFAS), ROTEADOR_ESTADO=str(self.base))
        rodar = lambda *a: subprocess.run(  # noqa: E731
            [sys.executable, "-I", str(Path(r.__file__)), "--cli", "tarefas", *a],
            capture_output=True, timeout=30, env=ambiente, check=False,
        )
        saida = rodar("listar").stdout.decode("utf-8")
        self.assertIn(tid, saida)
        self.assertIn("Backend Specialist", saida)
        self.assertEqual(rodar("fechar", tid).returncode, 0)
        self.assertEqual(tarefas.ler(tid)["estado"], "concluida")
        self.assertIn("nenhuma tarefa aberta", rodar("listar").stdout.decode("utf-8"))
        self.assertEqual(rodar("mostrar", "T-20000101-0001").returncode, 1)


class Caso2212(_Estado):
    """Reprodução simulada do caso de 22/12: duas tarefas, limite na B; a retomada
    tem de instruir o especialista e o `agent_id` de B (não o de A)."""

    def despachar(self, tipo: str, modelo: str, agente: str) -> None:
        c.ao_evento({"hook_event_name": "PostToolUse", "session_id": "s1", "cwd": CWD, "tool_name": "Agent",
                     "tool_use_id": f"toolu_{agente}", "tool_input": {"subagent_type": tipo, "model": modelo},
                     "tool_response": {"agentId": agente, "status": "async_launched"}})

    def test_retomada_instrui_a_tarefa_b(self):
        # Tarefa A: documentação (o log de 22/12 herdou daqui).
        a, _, _ = self.mensagem("documenta o fluxo de transferência no runbook",
                                self.resp("Documentation Writer", skill="documentation"))
        c.ao_evento({"hook_event_name": "UserPromptSubmit", "session_id": "s1", "cwd": CWD,
                     "prompt": "documenta o fluxo de transferência no runbook"})
        self.despachar("Documentation Writer", "sonnet", "a1")
        # Tarefa B: implementação, com o subagente que parou.
        b, _, _ = self.mensagem("implementa o handler de transferência no data_postgres",
                                self.resp("Backend Specialist", nivel="dificil", tarefa="nova"))
        self.assertNotEqual(a["tarefa_id"], b["tarefa_id"])
        c.ao_evento({"hook_event_name": "UserPromptSubmit", "session_id": "s1", "cwd": CWD,
                     "prompt": "implementa o handler de transferência no data_postgres"})
        self.despachar("Backend Specialist", "opus", "a2")
        self.assertEqual([s["agent_id"] for s in tarefas.ler(b["tarefa_id"])["subagentes"]], ["a2"])
        # Retornos internos (como os de 20:31 e 20:43) e o limite.
        c.ao_evento({"hook_event_name": "UserPromptSubmit", "session_id": "s1", "cwd": CWD,
                     "prompt": "<task-notification>\n<status>completed</status>"})
        c.ao_evento({"hook_event_name": "StopFailure", "session_id": "s1", "cwd": CWD, "error": "rate_limit"})
        limite = json.loads(c.ARQ_ESTADO.read_text(encoding="utf-8"))["sessoes"]["s1"]["limite"]
        self.assertEqual(limite["tarefa_id"], b["tarefa_id"])
        self.assertEqual(tarefas.ler(b["tarefa_id"])["estado"], "pausada_limite")
        # A retomada (roteador) herda B: especialista, modelo e subagente.
        registro, contexto, perguntas = self.mensagem("[continuidade] Retomada automática", None)
        self.assertIsNone(perguntas)
        self.assertEqual(registro["especialista"], "Backend Specialist")
        self.assertEqual(registro["modelo"], "opus")
        self.assertEqual(registro["tarefa_id"], b["tarefa_id"])
        self.assertIn("`a2`", contexto)
        self.assertNotIn("`a1`", contexto)
        self.assertNotIn("Documentation Writer", contexto)
        self.assertEqual(tarefas.ler(b["tarefa_id"])["estado"], "em_andamento")
        # A instrução do `claude -p` (continuidade) também cita B e o subagente.
        s = json.loads(c.ARQ_ESTADO.read_text(encoding="utf-8"))["sessoes"]["s1"]
        texto = c.instrucao(s, dict(c.PADRAO))
        self.assertIn(b["tarefa_id"], texto)
        self.assertIn("`a2` (Backend Specialist, opus", texto)
        fork = c.instrucao(s, dict(c.PADRAO), origem="s1")
        self.assertIn("não retomáveis daqui", fork)

    def test_subagent_stop_guarda_estado_e_resumo(self):
        b, _, _ = self.mensagem("implementa o handler", self.resp())
        self.despachar("Backend Specialist", "opus", "a2")
        c.ao_evento({"hook_event_name": "SubagentStop", "session_id": "s1", "cwd": CWD, "agent_id": "a2",
                     "agent_type": "Backend Specialist",
                     "last_assistant_message": "Pronto. senha=segredo123 " + "y" * 900})
        [sub] = tarefas.ler(b["tarefa_id"])["subagentes"]
        self.assertEqual(sub["estado"], "completed")
        self.assertLessEqual(len(sub["resumo"]), 500)
        self.assertNotIn("segredo123", sub["resumo"])


class LimiteNaoReabreTarefaFechada(_Estado):
    def test_tarefa_concluida_fica_concluida(self):
        b, _, _ = self.mensagem("implementa o handler", self.resp())
        tarefas.transicionar(b["tarefa_id"], "concluida")
        c.ao_evento({"hook_event_name": "UserPromptSubmit", "session_id": "s1", "cwd": CWD, "prompt": "x"})
        c.ao_evento({"hook_event_name": "StopFailure", "session_id": "s1", "cwd": CWD, "error": "rate_limit"})
        self.assertEqual(tarefas.ler(b["tarefa_id"])["estado"], "concluida")
        limite = json.loads(c.ARQ_ESTADO.read_text(encoding="utf-8"))["sessoes"]["s1"]["limite"]
        self.assertNotIn("tarefa_id", limite)

    def test_contador_da_vespera_sobrevive_a_virada(self):
        ontem = tarefas.agora() - timedelta(days=1)
        with mock.patch.object(tarefas, "agora", return_value=ontem):
            primeira = tarefas.criar("a", "s1")
        tarefas.criar("b", "s1")  # hoje: poda não pode apagar o contador de ontem
        with mock.patch.object(tarefas, "agora", return_value=ontem):
            segunda = tarefas.criar("c", "s1")
        self.assertNotEqual(primeira["id"], segunda["id"])


class ExecucaoComTarefa(_Estado):
    def test_iniciar_com_tarefa_liga_os_dois(self):
        t = tarefas.criar("implementa a fila", "s1")
        estado, _ = e.iniciar("fila", "implementa a fila", "feature/fila", tarefa_id=t["id"])
        self.assertEqual(estado["tarefa_id"], t["id"])
        self.assertEqual(tarefas.ler(t["id"])["execucao_slug"], "fila")
        with self.assertRaises(ValueError):
            e.iniciar("outra", "x", "feature/outra", tarefa_id="T-errado")

    def test_cli_iniciar_aceita_tarefa(self):
        t = tarefas.criar("implementa a fila", "s1")
        with mock.patch("sys.stdout"):
            self.assertEqual(e.main(["iniciar", "fila", "--branch", "feature/fila", "--tarefa", t["id"]]), 0)
        self.assertEqual(e.ler("fila")["tarefa_id"], t["id"])

    def test_migracao_cria_t_migr_e_e_idempotente(self):
        e.iniciar("antiga", "pedido antigo", "feature/antiga", especialista="Bug Fixer")
        pronta, _ = e.iniciar("pronta", "p", "feature/pronta")
        e.aplicar_passo(pronta, "relatorio", situacao="concluido")
        e.gravar(pronta)
        self.assertEqual(e.migrar_tarefas(), [("antiga", "T-migr-antiga")])
        self.assertEqual(e.migrar_tarefas(), [])
        tarefa = tarefas.ler("T-migr-antiga")
        self.assertEqual((tarefa["estado"], tarefa["execucao_slug"]), ("em_andamento", "antiga"))
        self.assertEqual(tarefa["decisao"]["especialista"], "Bug Fixer")
        self.assertEqual(e.ler("antiga")["tarefa_id"], "T-migr-antiga")
        self.assertIsNone(e.ler("pronta").get("tarefa_id"))


if __name__ == "__main__":
    unittest.main()
