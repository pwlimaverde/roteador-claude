"""Aceite da fase 4 do plano 49: camadas, configuração v2, plugin, ponto de entrada e instalação.

Sem Jev e sem rede. Tudo que grava usa diretório temporário; o instalador não
executa nenhum comando do sistema (sem `--aplicar`).
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import apoio_testes  # noqa: E402,F401 - isola caminhos e estado; antes dos módulos
import roteador as r  # noqa: E402

REPO = apoio_testes.REPO
sys.path.insert(0, str(REPO / "ferramentas"))
sys.path.insert(0, str(REPO / "python"))
import checar_camadas  # noqa: E402
import corpus  # noqa: E402
import instalar  # noqa: E402
from roteador_motor import VERSAO_MOTOR  # noqa: E402
from roteador_motor.adaptadores.agendadores import agendador  # noqa: E402
from roteador_motor.adaptadores.catalogo_arquivos import CatalogoArquivos  # noqa: E402
from roteador_motor.adaptadores.classificador_jev import ClassificadorJev  # noqa: E402
from roteador_motor.nucleo import config as nc  # noqa: E402
from roteador_motor.portas import Agendador, Catalogo, Classificador, FalhaClassificador  # noqa: E402

V1 = json.loads((REPO / "config" / "roteador.config.json").read_text(encoding="utf-8"))
ENTRADA = REPO / "python" / "entrada.py"


def ambiente_isolado(base: Path, projeto: Path) -> dict:
    return {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": str(base / "home"), "LANG": "C.UTF-8",
        "CLAUDE_PROJECT_DIR": str(projeto), "CLAUDE_CONFIG_DIR": str(base / "claude"),
        "ROTEADOR_CONTINUIDADE_DIR": str(base / "cont"), "ROTEADOR_CATALOGO": str(REPO / "corpus" / "catalogo"),
        "ROTEADOR_MACHINE": "TESTE", "ROTEADOR_CONTINUIDADE_CLAUDE": str(base / "sem-claude"),
    }


class Camadas(unittest.TestCase):
    def test_pacote_respeita_a_regra(self):
        self.assertEqual(checar_camadas.verificar(), [])

    def test_detecta_violacao(self):
        with tempfile.TemporaryDirectory() as tmp:
            nucleo = Path(tmp) / "nucleo"
            nucleo.mkdir()
            (nucleo / "ruim.py").write_text(
                "import os\nfrom roteador_motor.adaptadores import x\nfrom datetime import datetime\n"
                "import roteador\nagora = datetime.now()\n", encoding="utf-8")
            violacoes = checar_camadas.verificar(Path(tmp))
        texto = "\n".join(violacoes)
        for trecho in ("`os`", "camada `adaptadores`", "aplicação `roteador`", "relógio"):
            self.assertIn(trecho, texto)

    def test_adaptadores_cumprem_as_portas(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.assertIsInstance(CatalogoArquivos(["claude"], Path(tmp), Path(tmp)), Catalogo)
        self.assertIsInstance(ClassificadorJev(V1), Classificador)
        for nome in ("systemd", "cron", "schtasks"):
            self.assertIsInstance(agendador(nome), Agendador)


class ConfiguracaoV2(unittest.TestCase):
    def test_migracao_preserva_a_visao_interna(self):
        v2 = nc.migrar_v1_para_v2(V1)
        self.assertEqual(v2["versao"], 2)
        for chave in ("jev", "fase_para_skill", "skills_com_stub", "skills_fora_do_jev_prefixos"):
            self.assertNotIn(chave, v2)
        interna_v1, interna_v2 = nc.normalizar(V1), nc.normalizar(v2)
        self.assertEqual(interna_v1, interna_v2)
        for chave, valor in V1.items():
            if chave == "regras":
                self.assertEqual({k: interna_v1["regras"][k] for k in valor}, valor)
            else:
                self.assertEqual(interna_v1[chave], valor, chave)

    def test_modelo_do_repositorio_e_v2_valida(self):
        modelo = json.loads((REPO / "modelos" / "config.json").read_text(encoding="utf-8"))
        interna = nc.normalizar(modelo)
        self.assertEqual(modelo["versao"], 2)
        self.assertNotIn("modelo", modelo["classificador"])  # ID do modelo fora do arquivo versionado
        self.assertFalse(nc.extensao_ativa(interna, "execucao"))
        self.assertTrue(nc.extensao_ativa(interna, "regras_projeto"))

    def test_erros(self):
        with self.assertRaises(nc.ConfigInvalida):
            nc.normalizar(dict(V1, versao=3))
        with self.assertRaises(nc.ConfigInvalida):
            nc.normalizar({"versao": 2, "niveis": {}, "limiares": {}})

    def test_carregar_migra_no_layout_do_plugin_com_backup(self):
        with tempfile.TemporaryDirectory() as tmp:
            arquivo = Path(tmp) / "config.json"
            arquivo.write_text(json.dumps(V1), encoding="utf-8")
            with mock.patch.object(r, "ARQ_CONFIG", arquivo):
                interna = r.carregar_config()
                r.carregar_config()  # segunda leitura: já é v2, backup intacto
            self.assertEqual(json.loads(arquivo.read_text(encoding="utf-8"))["versao"], 2)
            self.assertEqual(json.loads((Path(tmp) / "config.json.v1.bak").read_text(encoding="utf-8")), V1)
            self.assertEqual(interna["jev"]["modelo"], V1["jev"]["modelo"])

    def test_layout_antigo_nunca_e_reescrito(self):
        with tempfile.TemporaryDirectory() as tmp:
            arquivo = Path(tmp) / "roteador.config.json"
            arquivo.write_text(json.dumps(V1), encoding="utf-8")
            with mock.patch.object(r, "ARQ_CONFIG", arquivo):
                r.carregar_config()
            self.assertEqual(json.loads(arquivo.read_text(encoding="utf-8")), V1)
            self.assertFalse((Path(tmp) / "roteador.config.json.v1.bak").exists())


class CatalogoEExtensoes(unittest.TestCase):
    def test_catalogo_claude_e_prioridade_da_primeira_fonte(self):
        with tempfile.TemporaryDirectory() as tmp:
            raiz = Path(tmp)
            (raiz / ".claude" / "skills" / "minha-skill").mkdir(parents=True)
            (raiz / ".claude" / "skills" / "minha-skill" / "SKILL.md").write_text(
                "---\nname: minha-skill\ndescription: faz algo\n---\n", encoding="utf-8")
            (raiz / ".claude" / "skills" / "code-review").mkdir()
            (raiz / ".claude" / "skills" / "code-review" / "SKILL.md").write_text(
                "---\ndescription: versão do projeto\n---\n", encoding="utf-8")
            (raiz / ".claude" / "agents").mkdir()
            (raiz / ".claude" / "agents" / "x.md").write_text("---\nname: Meu Agente\ndescription: d\n---\n",
                                                             encoding="utf-8")
            so_claude = CatalogoArquivos(["claude"], raiz / "nada", raiz)
            self.assertEqual(set(so_claude.skills()), {"minha-skill", "code-review"})
            self.assertIn("Meu Agente", so_claude.especialistas())
            ambos = CatalogoArquivos(["dotcontext", "claude"], REPO / "corpus" / "catalogo", raiz)
            self.assertNotEqual(ambos.skills()["code-review"], "versão do projeto")
            self.assertIn("minha-skill", ambos.skills())
            self.assertIn("general-purpose", ambos.especialistas())

    def test_skills_do_claude_como_fonte_nao_sao_duplicadas(self):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / ".claude" / "skills").mkdir(parents=True)
            with mock.patch.object(r, "RAIZ", Path(tmp)):
                v1 = nc.normalizar(V1)
                self.assertTrue(r.texto_status(v1, None, "on").startswith("⚠ skills duplicadas"))
                com_claude = dict(v1, catalogo={"fontes": ["dotcontext", "claude"]})
                self.assertEqual(r.texto_status(com_claude, None, "on"), "roteador: on")

    def test_extensoes_desligadas(self):
        config = nc.normalizar(nc.migrar_v1_para_v2(V1))
        for nome in ("prevc", "entrega_continua", "regras_projeto"):
            config["extensoes"][nome]["ativa"] = False
        registro: dict = {}
        self.assertEqual(r.anexar_entrega_continua("x", {"entregavel_texto": False}, registro, config), "x")
        self.assertNotIn("entrega_continua", registro)
        self.assertEqual(r.texto_regras(config), "")
        self.assertNotIn("[regra do dono]", r.regras_de_inicio(config, "on"))
        with mock.patch.object(r, "fase_ativa", return_value="P"), \
                mock.patch.object(r, "consultar_jev", return_value=({}, 1)), \
                mock.patch.object(r, "execucao_em_andamento", return_value=False):
            registro, _ = r.processar({"prompt": "segue", "session_id": ""}, config, seco=True)
        self.assertIsNone(registro.get("fase"))

    def test_regras_do_arquivo(self):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "regras.md").write_text("[regras] Regra do projeto X.", encoding="utf-8")
            config = dict(nc.normalizar(V1), regras={"arquivo": "regras.md", "no_inicio": True})
            with mock.patch.object(r, "ARQ_CONFIG", Path(tmp) / "config.json"):
                self.assertEqual(r.texto_regras(config), "[regras] Regra do projeto X.")


class Classificadores(unittest.TestCase):
    def test_regras_sem_rede_nao_marca_falha(self):
        config = dict(nc.normalizar(V1), classificador={"tipo": "regras"})
        with mock.patch.object(r, "execucao_em_andamento", return_value=False):
            registro, _ = r.processar({"prompt": "cria o endpoint", "session_id": ""}, config, seco=True)
        self.assertIsNone(registro.get("falha"))
        self.assertEqual(registro.get("skill"), None)

    def test_chave_e_modelo_pelo_ambiente(self):
        with mock.patch.dict(os.environ, {"ROTEADOR_JEV_MODELO": "modelo-x"}, clear=False):
            os.environ.pop("TYPESAFE_API_KEY", None)
            os.environ.pop("CLAUDE_PLUGIN_OPTION_CHAVE_CLASSIFICADOR", None)
            jev = ClassificadorJev(V1)
            self.assertEqual(jev.modelo, "modelo-x")
            with self.assertRaises(FalhaClassificador) as erro:
                jev.classificar({}, {})
            self.assertEqual(erro.exception.motivo, "chave_ausente")
            from roteador_motor.adaptadores import classificador_jev

            with mock.patch.dict(os.environ, {"CLAUDE_PLUGIN_OPTION_CHAVE_CLASSIFICADOR": "k"}):
                self.assertEqual(classificador_jev.chave(), "k")
        self.assertIs(r.FalhaJev, FalhaClassificador)


class PontoDeEntrada(unittest.TestCase):
    def rodar(self, evento, *argv, projeto_config=True):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            projeto = base / "projeto"
            (projeto / ".claude" / "roteador").mkdir(parents=True)
            if projeto_config:
                (projeto / ".claude" / "roteador" / "config.json").write_text(json.dumps(V1), encoding="utf-8")
            feito = subprocess.run(
                [sys.executable, "-I", str(ENTRADA), *(argv or ("hook",))],
                input=(evento if isinstance(evento, bytes) else json.dumps(evento).encode()),
                capture_output=True, timeout=60, env=ambiente_isolado(base, projeto), cwd=projeto, check=False)
            arquivos = sorted(str(p.relative_to(base)) for p in base.rglob("*") if p.is_file())
            return feito, arquivos

    def test_user_prompt_submit_junta_roteador_e_continuidade(self):
        feito, arquivos = self.rodar({"hook_event_name": "UserPromptSubmit", "prompt": "cria o endpoint",
                                      "session_id": "s1"})
        self.assertEqual(feito.returncode, 0)
        saida = json.loads(feito.stdout)["hookSpecificOutput"]
        self.assertEqual(saida["hookEventName"], "UserPromptSubmit")
        self.assertIn("[tarefa] T-", saida["additionalContext"])
        self.assertIn("projeto/.claude/roteador/decisoes.jsonl", arquivos)
        self.assertIn("projeto/.claude/roteador/config.json.v1.bak", arquivos)
        self.assertIn("cont/estado.json", arquivos)
        self.assertFalse(any(a.startswith("home/") for a in arquivos))

    def test_registro_tem_versoes(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            projeto = base / "projeto"
            (projeto / ".claude" / "roteador").mkdir(parents=True)
            (projeto / ".claude" / "roteador" / "config.json").write_text(json.dumps(V1), encoding="utf-8")
            subprocess.run([sys.executable, "-I", str(ENTRADA), "hook"],
                           input=json.dumps({"hook_event_name": "UserPromptSubmit", "prompt": "oi",
                                             "session_id": "s1"}).encode(),
                           capture_output=True, timeout=60, env=ambiente_isolado(base, projeto), check=False)
            linhas = (projeto / ".claude" / "roteador" / "decisoes.jsonl").read_text(encoding="utf-8").splitlines()
        registro = json.loads(linhas[-1])
        self.assertEqual(registro["versao_motor"], VERSAO_MOTOR)
        self.assertEqual(registro["versao_plugin"], VERSAO_MOTOR)
        self.assertIsInstance(registro["gancho_ms"], int)

    def test_projeto_sem_configuracao_usa_o_modelo_do_plugin(self):
        feito, arquivos = self.rodar({"hook_event_name": "UserPromptSubmit", "prompt": "cria o endpoint",
                                      "session_id": "s1"}, projeto_config=False)
        self.assertEqual(feito.returncode, 0)
        self.assertIn("[tarefa] T-", json.loads(feito.stdout)["hookSpecificOutput"]["additionalContext"])
        self.assertIn("projeto/.claude/roteador/decisoes.jsonl", arquivos)
        self.assertNotIn("projeto/.claude/roteador/config.json", arquivos)  # o modelo não é copiado
        self.assertFalse((REPO / "modelos" / "config.json.v1.bak").exists())

    def test_codigos_de_saida(self):
        casos = [
            ({"hook_event_name": "FileChanged", "file_path": "/nao/existe", "session_id": "s1"}, 0),
            ({"hook_event_name": "PermissionRequest", "session_id": "s1"}, 0),
            (b"isto nao e json", 0),
            ({"prompt": "sem evento"}, 0),
            ({"hook_event_name": "StopFailure", "error": "rate_limit", "session_id": "s1"}, 0),
        ]
        for evento, codigo in casos:
            with self.subTest(evento=evento):
                feito, _ = self.rodar(evento)
                self.assertEqual(feito.returncode, codigo)

    def test_gancho_nao_quebra_sem_pacote(self):
        """Erro de import do motor não pode sair com código diferente de 0 (2 bloquearia o prompt)."""
        with tempfile.TemporaryDirectory() as tmp:
            copia = Path(tmp) / "python"
            copia.mkdir()
            (copia / "entrada.py").write_text(ENTRADA.read_text(encoding="utf-8"), encoding="utf-8")
            feito = subprocess.run([sys.executable, "-I", str(copia / "entrada.py"), "hook"],
                                   input=b'{"hook_event_name": "UserPromptSubmit", "prompt": "x"}',
                                   capture_output=True, timeout=60, check=False,
                                   env=ambiente_isolado(Path(tmp), Path(tmp)))
        self.assertEqual(feito.returncode, 0)
        self.assertEqual(feito.stdout, b"")

    def test_comandos_de_linha(self):
        feito, _ = self.rodar(b"", "versao")
        self.assertIn(VERSAO_MOTOR, feito.stdout.decode())
        feito, _ = self.rodar(b"", "tarefa", "listar")
        self.assertIn("nenhuma tarefa aberta", feito.stdout.decode())
        feito, _ = self.rodar(b"", "comando-inexistente")
        self.assertEqual(feito.returncode, 2)


class Plugin(unittest.TestCase):
    def test_hooks_json_cobre_os_eventos_e_usa_a_raiz_do_plugin(self):
        hooks = json.loads((REPO / "hooks" / "hooks.json").read_text(encoding="utf-8"))["hooks"]
        esperados = {"UserPromptSubmit", "SessionStart", "Stop", "StopFailure", "Notification", "PreToolUse",
                     "PostToolUse", "SubagentStop", "FileChanged", "CwdChanged"}
        self.assertEqual(set(hooks), esperados)
        for evento, grupos in hooks.items():
            for grupo in grupos:
                for gancho in grupo["hooks"]:
                    # Motor Rust do plugin quando o binário existe; senão, o Python.
                    self.assertIn('r="${CLAUDE_PLUGIN_ROOT}/bin/roteador"', gancho["command"])
                    self.assertIn('exec "$r" hook', gancho["command"])
                    # Sonda antes do exec: binário que não roda nesta máquina cai no Python.
                    self.assertIn('"$r" versao </dev/null >/dev/null 2>&1', gancho["command"])
                    self.assertIn("${CLAUDE_PLUGIN_ROOT}/python/entrada.py", gancho["command"])
                    self.assertTrue(gancho["command"].rstrip().endswith("fi"))
        self.assertEqual(hooks["PostToolUse"][0]["matcher"], "Agent|Task")
        self.assertTrue(hooks["FileChanged"][0]["hooks"][0]["asyncRewake"])
        # Um gancho só por evento: o N9 (dois UserPromptSubmit) não volta.
        self.assertEqual(len(hooks["UserPromptSubmit"]), 1)

    @unittest.skipIf(os.name == "nt", "comando de gancho em sh")
    def test_hooks_json_recua_para_o_python_se_o_binario_nao_roda(self):
        comando = json.loads((REPO / "hooks" / "hooks.json").read_text(encoding="utf-8"))[
            "hooks"]["SessionStart"][0]["hooks"][0]["command"]
        with tempfile.TemporaryDirectory() as tmp:
            raiz = Path(tmp)
            (raiz / "bin").mkdir()
            binario = raiz / "bin" / "roteador"
            binario.write_bytes(b"\x7fELF\x00lixo")  # executável que o kernel recusa
            binario.chmod(0o755)
            (raiz / "python").mkdir()
            (raiz / "python" / "entrada.py").write_text(
                "import sys\nprint('recuo ' + ' '.join(sys.argv[1:]) + ' ' + sys.stdin.read())\n",
                encoding="utf-8")
            feito = subprocess.run(["sh", "-c", comando], input="{}", capture_output=True, text=True,
                                   env={**os.environ, "CLAUDE_PLUGIN_ROOT": str(raiz)}, check=False)
        self.assertEqual(feito.returncode, 0, feito.stderr)
        self.assertEqual(feito.stdout.strip(), "recuo hook {}")

    def test_manifesto(self):
        manifesto = json.loads((REPO / ".claude-plugin" / "plugin.json").read_text(encoding="utf-8"))
        self.assertEqual(manifesto["name"], "roteador")
        self.assertEqual(manifesto["version"], VERSAO_MOTOR)
        self.assertTrue(manifesto["userConfig"]["chave_classificador"]["sensitive"])
        marketplace = json.loads((REPO / ".claude-plugin" / "marketplace.json").read_text(encoding="utf-8"))
        self.assertEqual(marketplace["plugins"][0]["name"], manifesto["name"])
        for comando in ("roteador.md", "tarefas.md"):
            texto = (REPO / "commands" / comando).read_text(encoding="utf-8")
            self.assertIn("${CLAUDE_PLUGIN_ROOT}/python/entrada.py", texto)
        self.assertTrue((REPO / "skills" / "roteador-uso" / "SKILL.md").exists())


class Instalacao(unittest.TestCase):
    def test_projeto_vazio_e_idempotente(self):
        with tempfile.TemporaryDirectory() as tmp:
            projeto = Path(tmp)
            primeira = instalar.instalar_projeto(projeto)
            base = projeto / ".claude" / "roteador"
            config = json.loads((base / "config.json").read_text(encoding="utf-8"))
            self.assertEqual(config["catalogo"]["fontes"], ["claude"])
            self.assertIn("!config.json", (base / ".gitignore").read_text(encoding="utf-8"))
            self.assertTrue((base / "regras.md").read_text(encoding="utf-8").strip())
            (base / "regras.md").write_text("minha regra", encoding="utf-8")
            segunda = instalar.instalar_projeto(projeto)
            self.assertEqual((base / "regras.md").read_text(encoding="utf-8"), "minha regra")
            self.assertTrue(all(x.startswith(("mantido", "catálogo")) for x in segunda))
            self.assertTrue(any(x.startswith("gravado") for x in primeira))
            instalar.instalar_projeto(projeto, forcar=True)
            self.assertNotEqual((base / "regras.md").read_text(encoding="utf-8"), "minha regra")

    def test_detecta_dotcontext(self):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / ".context" / "skills").mkdir(parents=True)
            (Path(tmp) / ".context" / "workflow").mkdir()
            config = instalar.config_do_projeto(Path(tmp))
        self.assertEqual(config["catalogo"]["fontes"], ["dotcontext", "claude"])
        self.assertTrue(config["extensoes"]["prevc"]["ativa"])

    def test_agendadores_gravam_caminhos_resolvidos_sem_aplicar(self):
        for nome, arquivo in (("systemd", "roteador-continuidade.service"), ("cron", "roteador-continuidade.cron"),
                              ("schtasks", "roteador-continuidade.xml")):
            with self.subTest(nome=nome), tempfile.TemporaryDirectory() as tmp:
                destino = Path(tmp) / "agendador"
                with mock.patch.object(instalar.subprocess, "run", side_effect=AssertionError("não executa")):
                    linhas, codigo = instalar.instalar_agendador(nome, projeto=Path(tmp), destino=destino,
                                                                 usuario=True, intervalo_min=5, aplicar=False)
                self.assertEqual(codigo, 0)
                texto = (destino / arquivo).read_text(encoding="utf-16" if nome == "schtasks" else "utf-8")
                self.assertIn(str(instalar.ENTRADA), texto)
                self.assertIn("ROTEADOR_CONTINUIDADE_DIR", texto)
                self.assertTrue(any(x.startswith("para ativar") for x in linhas))
                if nome == "systemd":
                    self.assertIn("KillMode=process", texto)
                    self.assertTrue((destino / "roteador-continuidade.timer").exists())
                removido, _ = instalar.remover_agendador(nome, destino=destino, usuario=True, aplicar=False)
                self.assertFalse((destino / arquivo).exists())

    def test_cli_pelo_ponto_de_entrada(self):
        with tempfile.TemporaryDirectory() as tmp:
            projeto = Path(tmp) / "novo"
            projeto.mkdir()
            feito = subprocess.run([sys.executable, "-I", str(ENTRADA), "instalar", "--projeto", str(projeto)],
                                   capture_output=True, timeout=60, check=False,
                                   env=ambiente_isolado(Path(tmp), projeto))
            self.assertEqual(feito.returncode, 0, feito.stderr)
            self.assertTrue((projeto / ".claude" / "roteador" / "config.json").exists())
            self.assertIn("claude plugin install", feito.stdout.decode())


class Corpus(unittest.TestCase):
    def test_tamanho_e_dados(self):
        casos = corpus.carregar_casos()
        self.assertTrue(60 <= len(casos) <= 100, len(casos))
        texto = (REPO / "corpus" / "casos.json").read_text(encoding="utf-8")
        for proibido in ("/root", "/home/", "/opt/", "jev-1", "VPS"):
            self.assertNotIn(proibido, texto)

    def test_corpus_pelo_ponto_de_entrada(self):
        diferencas = corpus.conferir(corpus.MOTOR_PYTHON)
        self.assertEqual([nome for nome, _, _ in diferencas], [])


if __name__ == "__main__":
    unittest.main()
