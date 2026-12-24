"""Aceite da fase 2 do plano 49 (política, regras, estado por sessão, verificador).

Sem Jev e sem rede. O verificador paralelo usa processos de verdade (um `claude`
falso que dorme), com todo o estado em diretório temporário.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import textwrap
import time
import unittest
from datetime import timedelta
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import apoio_testes  # noqa: E402,F401 - isola caminhos e estado; antes dos módulos
import armazem  # noqa: E402
import avaliar_roteador as av  # noqa: E402
import continuidade as c  # noqa: E402
import roteador as r  # noqa: E402
import tarefas  # noqa: E402

CONFIG = json.loads(r.ARQ_CONFIG.read_text(encoding="utf-8"))
CWD = str(apoio_testes.PROJETO)
CORPUS = Path(__file__).resolve().parents[1] / "corpus" / "exemplos.jsonl"


def respostas(nivel: str, conf: float, risco: float = 0.1, cont: float | None = None) -> dict:
    resp = {"nivel": {"choice": nivel, "confidence": conf}, "risco": {"noul": risco},
            "especialista": {"choice": "Backend Specialist", "confidence": 0.9}}
    if cont is not None:
        resp["continuacao"] = {"noul": cont}
    return resp


class PoliticaV2(unittest.TestCase):
    V1 = dict(CONFIG, politica={"versao": 1})
    V2 = dict(CONFIG, politica={"versao": 2})
    ANTERIOR = {"nivel_final": "dificil", "especialista": "Backend Specialist", "skill": None}

    def test_confianca_baixa_nao_leva_rotina_a_dificil(self):
        self.assertEqual(r.decidir(self.V1, respostas("rotina", 0.4), texto="x", anterior=None)["nivel_final"],
                         "dificil")
        d = r.decidir(self.V2, respostas("rotina", 0.4), texto="x", anterior=None)
        self.assertEqual((d["nivel_final"], d["escalada"]), ("rotina", None))

    def test_confianca_baixa_ainda_leva_simples_a_rotina(self):
        d = r.decidir(self.V2, respostas("simples", 0.4), texto="x", anterior=None)
        self.assertEqual((d["nivel_final"], d["escalada"]), ("rotina", "confianca"))

    def test_risco_alto_continua_subindo(self):
        d = r.decidir(self.V2, respostas("rotina", 0.9, risco=0.9), texto="x", anterior=None)
        self.assertEqual((d["nivel_final"], d["escalada"]), ("dificil", "risco"))

    def test_continuacao_curta_e_segura_desce(self):
        resp = respostas("simples", 0.9, risco=0.1, cont=0.9)
        self.assertEqual(r.decidir(self.V1, resp, texto="pode commitar", anterior=self.ANTERIOR)["nivel_final"],
                         "dificil")
        self.assertEqual(r.decidir(self.V2, resp, texto="pode commitar", anterior=self.ANTERIOR)["nivel_final"],
                         "simples")

    def test_continuacao_sem_certeza_herda_o_nivel(self):
        for resp in (respostas("simples", 0.7, cont=0.9), respostas("simples", 0.9, risco=0.5, cont=0.9)):
            with self.subTest(resp=resp):
                d = r.decidir(self.V2, resp, texto="ok", anterior=self.ANTERIOR)
                self.assertEqual((d["nivel_final"], d["escalada"]), ("dificil", "continuacao"))

    def test_corpus_registrado_opus_ate_45_por_cento_sem_rebaixar_dificil(self):
        dist = av.distribuicao_gravada(CORPUS, CONFIG, 2)
        self.assertGreater(dist["total"], 20)
        self.assertLessEqual(dist["niveis"].get("dificil", 0) / dist["total"], 0.45)
        self.assertEqual(dist["rebaixados_dificil"], [])
        # Sanidade: a reconstrução reproduz quase todo o log com a política antiga.
        v1 = av.distribuicao_gravada(CORPUS, CONFIG, 1)
        self.assertGreaterEqual(v1["reproduz_log"] / v1["total"], 0.85)


class _EstadoRoteador(unittest.TestCase):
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
            mock.patch.object(tarefas, "DIR_TAREFAS", base / "tarefas"),
        ]
        for p in self._patches:
            p.start()

    def tearDown(self):
        for p in reversed(self._patches):
            p.stop()
        self._tmp.cleanup()

    def modo(self, valor: str) -> None:
        r.ARQ_MODO.write_text(valor + "\n", encoding="utf-8")

    def mensagem(self, prompt: str, sid: str, resp: dict) -> tuple[dict, str]:
        """Como o `main` do gancho: processa, grava status e sessão."""
        with mock.patch.object(r, "consultar_jev", return_value=(resp, 12)), \
                mock.patch.object(r, "execucao_em_andamento", return_value=False):
            registro, contexto = r.processar({"prompt": prompt, "session_id": sid}, CONFIG)
        status = r.texto_status(CONFIG, registro, registro["modo"])
        r.registrar(CONFIG, registro)
        r.registrar_sessao(registro, status)
        return registro, contexto


class RegrasNoInicio(_EstadoRoteador):
    RESP = dict(respostas("rotina", 0.9), skill={"choice": "bug-investigation", "confidence": 0.9,
                                                    "probabilities": {"bug-investigation": 0.9}},
                entregavel_texto={"noul": 0.1}, continuacao={"noul": 0.9})

    def test_contexto_do_modo_on_abaixo_de_1200_caracteres(self):
        self.modo("on")
        r.regras_para_sessao("s1")  # SessionStart já injetou as regras
        aberta = tarefas.criar("corrige o bug do worker que processa duas vezes", "s1",
                               {"nivel": "rotina", "especialista": "Bug Fixer", "skill": "bug-investigation"})
        resp = dict(self.RESP, tarefa={"choice": aberta["id"], "confidence": 0.9})
        with mock.patch.object(r, "consultar_jev", return_value=(resp, 12)), \
                mock.patch.object(r, "execucao_em_andamento", return_value=True):
            registro, contexto = r.processar({"prompt": "corrige agora o outro caso", "session_id": "s1"}, CONFIG)
        # Pior caso: skill, continuação, falha nenhuma e entrega contínua anexada.
        self.assertTrue(registro["retomar"])
        self.assertTrue(registro.get("entrega_continua"))
        self.assertIn(r.REGRA_COORDENADOR, contexto)
        self.assertIn(r.LEMBRETE_REGRAS, contexto)
        self.assertNotIn(r.REGRA_AUTONOMIA, contexto)
        self.assertLess(len(contexto), 1200, contexto)

    def test_sem_session_start_injeta_uma_vez_e_depois_so_lembra(self):
        self.modo("skills")
        _, primeiro = self.mensagem("investiga o bug do worker", "s2", self.RESP)
        self.assertIn(r.REGRA_AUTONOMIA, primeiro)
        _, segundo = self.mensagem("e o outro bug do worker?", "s2", self.RESP)
        self.assertNotIn(r.REGRA_AUTONOMIA, segundo)
        self.assertIn(r.LEMBRETE_REGRAS, segundo)

    def test_troca_de_modo_reinjeta_com_a_delegacao(self):
        self.modo("skills")
        r.regras_para_sessao("s3")
        self.modo("on")
        _, contexto = self.mensagem("investiga o bug do worker", "s3", self.RESP)
        self.assertIn(r.REGRA_DELEGACAO, contexto)

    def test_session_start_da_continuidade_entrega_as_regras(self):
        with mock.patch.object(c, "DIR_ESTADO", Path(self._tmp.name) / "cont"), \
                mock.patch.object(c, "ARQ_ESTADO", Path(self._tmp.name) / "cont" / "estado.json"), \
                mock.patch.object(c, "ARQ_LOG", Path(self._tmp.name) / "cont" / "log.jsonl"), \
                mock.patch.object(c, "ARQ_STATUS", Path(self._tmp.name) / "cont" / "status.txt"), \
                mock.patch.object(c, "TRAVA_ESTADO", Path(self._tmp.name) / "cont" / "estado.lock"):
            for source in ("startup", "compact"):
                with self.subTest(source=source):
                    contexto = c.ao_evento({"hook_event_name": "SessionStart", "session_id": "s4",
                                            "cwd": CWD, "source": source})
                    self.assertIn(r.REGRA_AUTONOMIA, contexto)
                    self.assertEqual(r.ler_sessao("s4")["regras"]["source"], source)
            fora = c.ao_evento({"hook_event_name": "SessionStart", "session_id": "s5", "cwd": "/",
                                "source": "startup"})
            self.assertNotIn(r.REGRA_AUTONOMIA, fora)

    def test_regras_desligadas_seguem_por_mensagem(self):
        self.modo("skills")
        config = dict(CONFIG, regras={"no_inicio": False})
        with mock.patch.object(r, "consultar_jev", return_value=(self.RESP, 12)):
            _, contexto = r.processar({"prompt": "investiga o bug", "session_id": "s6"}, config)
        self.assertIn(r.REGRA_AUTONOMIA, contexto)
        self.assertNotIn(r.LEMBRETE_REGRAS, contexto)


class EstadoPorSessao(_EstadoRoteador):
    RESP = dict(respostas("dificil", 0.9), skill={"choice": "nenhuma", "confidence": 0.9,
                                                     "probabilities": {"nenhuma": 0.9}})

    def test_duas_sessoes_tem_status_diferentes(self):
        self.modo("on")
        self.mensagem("investiga a falha do deploy", "sa", self.RESP)
        self.mensagem("troca o texto do botão", "sb", dict(self.RESP, nivel={"choice": "simples",
                                                                             "confidence": 0.95}))
        linha_a = r.status_linha({"session_id": "sa"}).splitlines()[0]
        linha_b = r.status_linha({"session_id": "sb"}).splitlines()[0]
        self.assertIn("difícil", linha_a)
        self.assertIn("simples", linha_b)
        self.assertNotEqual(linha_a, linha_b)

    def test_status_linha_pelo_cli_le_o_session_id_do_stdin(self):
        self.modo("on")
        self.mensagem("investiga a falha do deploy", "sa", self.RESP)
        proc = subprocess.run(
            [sys.executable, "-I", str(Path(r.__file__)), "--cli", "status-linha"],
            input=json.dumps({"session_id": "sa"}).encode(), capture_output=True, timeout=30, check=True,
            env=dict(os.environ, ROTEADOR_ESTADO=str(r.DIR_ESTADO)),
        )
        self.assertIn("difícil", proc.stdout.decode("utf-8"))

    def test_modo_skills_nao_grava_nivel_ficticio(self):
        self.modo("skills")
        registro, _ = self.mensagem("investiga a falha do deploy", "sc", self.RESP)
        self.assertNotIn("nivel_final", registro)
        self.assertNotIn("especialista", registro)
        self.assertIsNone(r.ler_ultima_decisao("sc", so_roteadas=True))
        self.assertIsNotNone(r.ler_ultima_decisao("sc"))

    def test_anterior_vem_da_sessao_sem_janela_de_64_kb(self):
        self.modo("on")
        self.mensagem("investiga a falha do deploy", "sd", self.RESP)
        # 100 KB de linhas de outras sessões no log não escondem a decisão (defeito 12).
        with r.ARQ_LOG.open("a", encoding="utf-8") as arq:
            for i in range(400):
                arq.write(json.dumps({"session_id": f"x{i}", "atalho": "retorno_interno", "mensagem": "y" * 240}) + "\n")
        self.assertEqual(r.ler_ultima_decisao("sd", so_roteadas=True)["nivel_final"], "dificil")


class RotacaoSobTrava(unittest.TestCase):
    def test_escritores_paralelos_nao_perdem_linhas(self):
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "decisoes.jsonl"
            codigo = textwrap.dedent(f"""
                import sys; sys.path.insert(0, {str(Path(__file__).resolve().parent)!r})
                import armazem; from pathlib import Path
                for i in range(150):
                    armazem.acrescentar_jsonl(Path({str(log)!r}), {{"p": sys.argv[1], "i": i}}, max_bytes=10**9)
            """)
            procs = [subprocess.Popen([sys.executable, "-I", "-c", codigo, str(n)]) for n in range(3)]
            for proc in procs:
                self.assertEqual(proc.wait(timeout=60), 0)
            linhas = [json.loads(x) for x in log.read_text(encoding="utf-8").splitlines()]
            self.assertEqual(len(linhas), 450)

    def test_gira_acima_do_teto(self):
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "decisoes.jsonl"
            for i in range(20):
                armazem.acrescentar_jsonl(log, {"i": i, "x": "y" * 50}, max_bytes=500)
            self.assertTrue(log.with_name("decisoes.jsonl.1").exists())
            self.assertEqual(oct(log.stat().st_mode & 0o777), "0o600")


class _EstadoContinuidade(unittest.TestCase):
    def setUp(self):
        self._dir = tempfile.TemporaryDirectory()
        self.base = Path(self._dir.name)
        self._patches = [
            mock.patch.object(c, "DIR_ESTADO", self.base),
            mock.patch.object(c, "ARQ_ESTADO", self.base / "estado.json"),
            mock.patch.object(c, "ARQ_LOG", self.base / "log.jsonl"),
            mock.patch.object(c, "ARQ_STATUS", self.base / "status.txt"),
            mock.patch.object(c, "ARQ_CONFIG_LOCAL", self.base / "config.json"),
            mock.patch.object(c, "TRAVA_ESTADO", self.base / "estado.lock"),
            mock.patch.object(c, "TRAVA_VERIFICACAO", self.base / "verificar.lock"),
            mock.patch.object(c, "escrever"),
            mock.patch.object(c, "notificar"),
        ]
        for p in self._patches:
            p.start()
        self.processos: list[subprocess.Popen] = []

    def tearDown(self):
        for proc in self.processos:
            proc.kill()
            proc.wait()
        for p in reversed(self._patches):
            p.stop()
        self._dir.cleanup()

    def vencidas(self, *sids: str) -> None:
        with c.estado_travado() as estado:
            for sid in sids:
                estado["sessoes"][sid] = dict(
                    c.nova_sessao(sid), situacao="limite", cwd=CWD, cwd_projeto=CWD,
                    proxima_verificacao=c.iso(c.agora() - timedelta(minutes=1)),
                    limite={"erro": "rate_limit", "detectado_em": c.iso(c.agora() - timedelta(hours=1))},
                )

    def dormir(self, sid: str) -> int:
        proc = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"])
        self.processos.append(proc)
        return proc.pid

    def estado(self) -> dict:
        return json.loads(c.ARQ_ESTADO.read_text(encoding="utf-8"))


class VerificadorLimitaParalelas(_EstadoContinuidade):
    def test_tres_vencidas_lanca_duas_e_a_terceira_espera(self):
        self.vencidas("s1", "s2", "s3")
        with mock.patch.object(c, "lancar_trabalhador", side_effect=self.dormir) as lancar, \
                mock.patch.object(c, "modo_de_lancamento", return_value=(True, "teste")):
            c.verificar()
            self.assertEqual(lancar.call_count, 2)
            estado = self.estado()
            self.assertEqual(sum(1 for s in estado["sessoes"].values() if s.get("retomada_pid")), 2)
            self.assertIn("retomada_paralela_negada", c.ARQ_LOG.read_text(encoding="utf-8"))
            # Nada termina: na passada seguinte não há vaga.
            c.verificar()
            self.assertEqual(lancar.call_count, 2)
            # Um termina: a terceira entra.
            self.processos[0].kill()
            self.processos[0].wait()
            c.verificar()
            self.assertEqual(lancar.call_count, 3)

    def test_retomando_com_pid_morto_volta_para_a_fila(self):
        morto = subprocess.Popen([sys.executable, "-c", "pass"])
        morto.wait()
        with c.estado_travado() as estado:
            estado["sessoes"]["s1"] = dict(
                c.nova_sessao("s1"), situacao="retomando", cwd=CWD, cwd_projeto=CWD, retomada_pid=morto.pid,
                retomada_iniciada_em=c.iso(c.agora() - timedelta(minutes=5)),
            )
        with mock.patch.object(c, "lancar_trabalhador", side_effect=self.dormir) as lancar, \
                mock.patch.object(c, "modo_de_lancamento", return_value=(True, "teste")):
            c.verificar()
        lancar.assert_called_once_with("s1")
        self.assertIn("retomada_recuperada", c.ARQ_LOG.read_text(encoding="utf-8"))

    def test_sem_destacar_roda_em_threads_em_paralelo(self):
        self.vencidas("s1", "s2")

        def executor_falso(sid, s, cfg, fork, nome=None):
            time.sleep(0.6)
            return {"ok": True, "codigo": 0, "subtype": "success", "sessao": None, "texto": "pronto"}

        inicio = time.monotonic()
        with mock.patch.object(c, "executar_retomada", side_effect=executor_falso), \
                mock.patch.object(c, "modo_de_lancamento", return_value=(False, "teste")):
            c.verificar()
        self.assertLess(time.monotonic() - inicio, 1.1)
        self.assertEqual({s["situacao"] for s in self.estado()["sessoes"].values()}, {"concluida"})
        # O PID não fica gravado depois do fim (reuso de PID ocuparia vaga).
        self.assertFalse(any("retomada_pid" in s for s in self.estado()["sessoes"].values()))

    def test_session_start_com_regras_e_relatorios_cabe_no_teto(self):
        with c.estado_travado() as estado:
            estado["sessoes"]["s1"] = dict(c.nova_sessao("s1"), cwd=CWD, cwd_projeto=CWD)
            for i in range(3):
                c.enfileirar_relatorio(estado, "s1", CWD, "f1", f"relatório {i}\n" + "x" * 4800)
        with mock.patch.object(c, "regras_da_sessao", return_value="R" * 2300):
            contexto = c.ao_evento({"hook_event_name": "SessionStart", "session_id": "s1", "cwd": CWD,
                                    "source": "startup"})
        self.assertTrue(contexto.startswith("R" * 2300))
        self.assertLess(len(contexto), 10_000)

    def test_modo_de_lancamento_respeita_o_killmode(self):
        cfg = dict(c.PADRAO)
        with mock.patch.dict(os.environ, {"INVOCATION_ID": "x"}), \
                mock.patch.object(c, "unidade_systemd", return_value="roteador-continuidade.service"):
            for saida, esperado in (("control-group\n", False), ("process\n", True), ("mixed\n", False)):
                with self.subTest(saida=saida), mock.patch.object(
                    c.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, saida, "")
                ):
                    self.assertEqual(c.modo_de_lancamento(cfg)[0], esperado)
        self.assertEqual(c.modo_de_lancamento(dict(cfg, retomada_destacada=False))[0], False)
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("INVOCATION_ID", None)
            self.assertEqual(c.modo_de_lancamento(cfg)[0], True)


class VerificadorParaleloDeVerdade(unittest.TestCase):
    """Processos reais: `--verificar` lança dois trabalhadores que rodam juntos."""

    def test_duas_retomadas_ao_mesmo_tempo_e_a_terceira_espera(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            marcas = base / "marcas"
            marcas.mkdir()
            claude = base / "claude-falso"
            claude.write_text(
                f"#!{sys.executable}\n"
                "import json, os, sys, time\n"
                f"marcas = {str(marcas)!r}\n"
                "sid = sys.argv[sys.argv.index('--resume') + 1]\n"
                "open(os.path.join(marcas, sid + '.inicio'), 'w').write(str(time.time()))\n"
                "time.sleep(1.5)\n"
                "open(os.path.join(marcas, sid + '.fim'), 'w').write(str(time.time()))\n"
                "print(json.dumps({'type': 'result', 'subtype': 'success', 'is_error': False, "
                "'result': 'Resultado da retomada automática: ok', 'session_id': sid}))\n",
                encoding="utf-8",
            )
            claude.chmod(0o755)
            cont = base / "cont"
            cont.mkdir()
            agora = c.agora()
            sessoes = {
                sid: dict(c.nova_sessao(sid), situacao="limite", cwd=CWD, cwd_projeto=CWD,
                          proxima_verificacao=c.iso(agora - timedelta(minutes=1)),
                          limite={"erro": "rate_limit", "detectado_em": c.iso(agora - timedelta(hours=1))})
                for sid in ("p1", "p2", "p3")
            }
            (cont / "estado.json").write_text(json.dumps({"sessoes": sessoes}), encoding="utf-8")
            ambiente = dict(os.environ, ROTEADOR_CONTINUIDADE_DIR=str(cont), ROTEADOR_CONTINUIDADE_CLAUDE=str(claude),
                            CLAUDE_CONFIG_DIR=str(base / "claude"))
            ambiente.pop("INVOCATION_ID", None)
            subprocess.run([sys.executable, "-I", str(Path(c.__file__)), "--verificar"], env=ambiente,
                           capture_output=True, timeout=60, check=True)
            limite = time.monotonic() + 30
            while time.monotonic() < limite and len(list(marcas.glob("*.fim"))) < 2:
                time.sleep(0.2)
            fins = sorted(p.stem for p in marcas.glob("*.fim"))
            self.assertEqual(len(fins), 2, fins)
            ini = {p.stem: float(p.read_text()) for p in marcas.glob("*.inicio")}
            fim = {p.stem: float(p.read_text()) for p in marcas.glob("*.fim")}
            a, b = fins
            self.assertLess(ini[b], fim[a])  # sobrepostas: rodaram ao mesmo tempo
            self.assertLess(ini[a], fim[b])
            terceira = ({"p1", "p2", "p3"} - set(fins)).pop()
            self.assertNotIn(terceira, ini)  # esperou o limite de 2
            # Espera os trabalhadores gravarem o resultado e confere o estado.
            while time.monotonic() < limite:
                estado = json.loads((cont / "estado.json").read_text(encoding="utf-8"))
                if all(estado["sessoes"][s]["situacao"] == "concluida" for s in fins):
                    break
                time.sleep(0.2)
            self.assertEqual({estado["sessoes"][s]["situacao"] for s in fins}, {"concluida"})
            self.assertEqual(estado["sessoes"][terceira]["situacao"], "limite")


class ListasDeSkills(unittest.TestCase):
    def test_fora_do_classificador_sai_e_com_stub_fica(self):
        skills = {"commit-message": "x", "pr-review": "y", "prevc-planning": "z"}
        config = dict(CONFIG, skills_fora_do_classificador=["pr-review"])
        self.assertEqual(sorted(r.skills_elegiveis(config, skills)), ["commit-message"])
        self.assertIn("commit-message", CONFIG["skills_com_stub"])

    def test_validador_acusa_a_chave_antiga(self):
        import validar_skills as v

        config = dict(CONFIG, skills_manuais=["code-review"])
        erros, _, _ = v.validar(r.DIR_SKILLS, config, r.DIR_AGENTES, Path(tempfile.gettempdir()) / "nada")
        self.assertTrue(any("skills_manuais" in e for e in erros))


if __name__ == "__main__":
    unittest.main()
