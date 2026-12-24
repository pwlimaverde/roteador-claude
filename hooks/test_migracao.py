"""Kill switch do ponto de entrada e script de troca dos ganchos do VPS (plano 49, 4.7/M5.5).

Tudo em diretório temporário: nenhum settings, unit ou estado real é lido ou gravado,
e o `systemctl` nunca é chamado (`--sem-recarregar`).
"""

from __future__ import annotations

import apoio_testes  # noqa: F401  (isola o ambiente antes de tudo)

import contextlib
import hashlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO = apoio_testes.REPO
sys.path.insert(0, str(REPO / "instalar"))
import trocar_ganchos_vps as troca  # noqa: E402

ENTRADA = REPO / "python" / "entrada.py"
LEGADO = json.loads((REPO / "modelos" / "legado" / "settings.json").read_text(encoding="utf-8"))
CONTINUIDADE = "/opt/x/smart-agent-config/.claude/hooks/continuidade.py"


def _troca_legado(valor):
    """O modelo legado usa `<CONTINUIDADE>` no lugar do caminho absoluto."""
    return json.loads(json.dumps(valor).replace("<CONTINUIDADE>", CONTINUIDADE))


UNIT = """[Unit]
Description=continuidade

[Service]
Type=oneshot
Environment=HOME=/root
Environment=ROTEADOR_MACHINE=VPS
ExecStart=/usr/bin/python3 /opt/x/smart-agent-config/.claude/hooks/continuidade.py --verificar
TimeoutStartSec=5h
"""


def _sha(caminho: Path) -> str:
    return hashlib.sha256(caminho.read_bytes()).hexdigest()


class TesteKillSwitch(unittest.TestCase):
    def _rodar(self, args, stdin, **env):
        ambiente = {**os.environ, **env}
        return subprocess.run([sys.executable, "-I", str(ENTRADA), *args], input=stdin.encode(),
                              capture_output=True, timeout=60, check=False, env=ambiente)

    def setUp(self):
        self.chave = Path(os.environ["CLAUDE_CONFIG_DIR"]) / "roteador-desligado"
        self.chave.parent.mkdir(parents=True, exist_ok=True)
        self.addCleanup(self.chave.unlink, missing_ok=True)

    def test_arquivo_desliga_o_gancho(self):
        self.chave.touch()
        feito = self._rodar(["hook"], json.dumps({"hook_event_name": "SessionStart", "session_id": "k1",
                                                  "cwd": str(apoio_testes.PROJETO)}))
        self.assertEqual(feito.returncode, 0)
        self.assertEqual(feito.stdout, b"")

    def test_variavel_desliga_o_gancho_e_o_verificador(self):
        evento = json.dumps({"hook_event_name": "SessionStart", "session_id": "k3", "cwd": str(apoio_testes.PROJETO)})
        feito = self._rodar(["hook"], evento, ROTEADOR_DESLIGADO="1")
        self.assertEqual((feito.returncode, feito.stdout), (0, b""))
        self.assertIn(b"hookSpecificOutput", self._rodar(["hook"], evento, ROTEADOR_DESLIGADO="0").stdout)
        feito = self._rodar(["verificar", "--seco"], "", ROTEADOR_DESLIGADO="sim")
        self.assertEqual(feito.returncode, 0)
        self.assertIn(b"desligado", feito.stderr)

    def test_sem_kill_switch_o_gancho_responde(self):
        feito = self._rodar(["hook"], json.dumps({"hook_event_name": "SessionStart", "session_id": "k2",
                                                  "cwd": str(apoio_testes.PROJETO)}))
        self.assertEqual(feito.returncode, 0)
        self.assertIn(b"hookSpecificOutput", feito.stdout)


class TesteTransformacoes(unittest.TestCase):
    def test_tira_so_os_ganchos_manuais(self):
        settings = _troca_legado({"hooks": LEGADO["global"]["hooks"], "env": {"A": "1"}})
        settings["hooks"]["PreToolUse"] = [{"matcher": "Bash", "hooks": [
            {"type": "command", "command": "python3", "args": ["/opt/x/.claude/hooks/guardrails.py"]}]}]
        novo, removidos = troca.tirar_legados(settings)
        self.assertGreater(removidos, 0)
        self.assertEqual(list(novo["hooks"]), ["PreToolUse"])
        self.assertEqual(novo["env"], {"A": "1"})
        # O original não é alterado.
        self.assertIn("UserPromptSubmit", settings["hooks"])

    def test_sem_ganchos_restantes_a_chave_sai(self):
        novo, _ = troca.tirar_legados(_troca_legado({"hooks": LEGADO["global"]["hooks"]}))
        self.assertNotIn("hooks", novo)

    def test_local_habilita_o_plugin(self):
        novo = troca.settings_local_novo({"permissions": {"allow": ["Bash(ls)"]}}, Path("/plug"))
        self.assertEqual(novo["permissions"], {"allow": ["Bash(ls)"]})
        self.assertEqual(novo["enabledPlugins"], {"roteador@roteador-claude": True})
        self.assertEqual(novo["extraKnownMarketplaces"]["roteador-claude"]["source"],
                         {"source": "directory", "path": "/plug"})
        self.assertIn("status-linha", novo["statusLine"]["command"])

    def test_unit_troca_execstart_e_mantem_o_resto(self):
        nova = troca.unit_nova(UNIT, Path("/plug"), Path("/proj"))
        self.assertIn('ExecStart=/usr/bin/python3 -I "/plug/python/entrada.py" verificar', nova)
        self.assertIn('Environment="CLAUDE_PROJECT_DIR=/proj"', nova)
        self.assertEqual(nova.count("KillMode=process"), 1)
        self.assertIn("TimeoutStartSec=5h", nova)
        self.assertEqual(troca.unit_nova(nova, Path("/plug"), Path("/proj")), nova)  # idempotente

    def test_unit_com_varios_execstart_fica_com_um(self):
        texto = UNIT.replace("ExecStart=/usr/bin/python3", "ExecStart=\nExecStart=/usr/bin/python3") + \
            "ExecStart=/bin/true\n"
        nova = troca.unit_nova(texto, Path("/plug"), Path("/proj"))
        self.assertEqual(nova.count("ExecStart="), 1)
        self.assertEqual(nova.count("KillMode="), 1)

    def test_diff_esconde_env_e_segredos(self):
        texto = troca.texto_json({"env": {"TYPESAFE_API_KEY": "valor-secreto-123"}, "x": "token=abc123"})
        exibido = troca._para_exibir(texto)
        self.assertNotIn("valor-secreto-123", exibido)
        self.assertNotIn("abc123", exibido)
        self.assertIn("Environment=API_TOKEN=<oculto>", troca._para_exibir("Environment=API_TOKEN=xyz\n"))


class TesteScript(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="roteador-troca-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.claude = self.tmp / "claude"
        self.projeto = self.tmp / "proj"
        (self.projeto / ".claude").mkdir(parents=True)
        self.claude.mkdir()
        self.glob = self.claude / "settings.json"
        self.proj = self.projeto / ".claude" / "settings.json"
        self.local = self.projeto / ".claude" / "settings.local.json"
        self.unit = self.tmp / "roteador-continuidade.service"
        self.claude_json = self.tmp / "claude.json"
        self.glob.write_text(troca.texto_json(_troca_legado({"env": {"X": "1"}, **LEGADO["global"]})),
                             encoding="utf-8")
        os.chmod(self.glob, 0o600)
        self.proj.write_text(troca.texto_json(_troca_legado(LEGADO["projeto"])), encoding="utf-8")
        self.unit.write_text(UNIT, encoding="utf-8")
        self.confiar(True)
        self.antes = {p: _sha(p) for p in (self.glob, self.proj, self.unit)}
        self.env = {"CLAUDE_CONFIG_DIR": str(self.claude), "ROTEADOR_CONTINUIDADE_DIR": str(self.tmp / "cont")}
        self.velho = {k: os.environ.get(k) for k in self.env}
        os.environ.update(self.env)
        self.addCleanup(self._restaurar_env)

    def confiar(self, sim: bool):
        projetos = {str(self.projeto.resolve()): {"hasTrustDialogAccepted": sim}}
        self.claude_json.write_text(json.dumps({"projects": projetos}), encoding="utf-8")

    def _restaurar_env(self):
        for k, v in self.velho.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v

    def _rodar(self, *args) -> tuple[int, str]:
        saida, erro = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(saida), contextlib.redirect_stderr(erro):
            codigo = troca.main(["--projeto", str(self.projeto), "--unit", str(self.unit), "--sem-recarregar",
                                 "--claude-json", str(self.claude_json), *args])
        return codigo, saida.getvalue() + erro.getvalue()

    def _intacto(self):
        self.assertEqual({p: _sha(p) for p in self.antes}, self.antes)
        self.assertFalse(self.local.exists())

    def test_seco_nao_grava_nada(self):
        codigo, saida = self._rodar()
        self.assertEqual(codigo, 0)
        self.assertIn("modo seco", saida)
        self.assertIn("6 gancho(s) manual(is) removido(s)", saida)
        self._intacto()
        self.assertFalse((self.claude / "roteador-troca-backups").exists())

    def test_aplicar_e_reverter_byte_a_byte(self):
        codigo, saida = self._rodar("--aplicar")
        self.assertEqual(codigo, 0, saida)
        self.assertNotIn("hooks", json.loads(self.glob.read_text(encoding="utf-8")))
        self.assertEqual(self.glob.stat().st_mode & 0o777, 0o600)
        self.assertEqual(troca.contar_legados(json.loads(self.proj.read_text(encoding="utf-8"))), 0)
        local = json.loads(self.local.read_text(encoding="utf-8"))
        self.assertTrue(local["enabledPlugins"]["roteador@roteador-claude"])
        self.assertIn('entrada.py" verificar', self.unit.read_text(encoding="utf-8"))
        self.assertFalse((self.claude / "roteador-desligado").exists())
        backup = troca.ultimo_backup(self.claude / "roteador-troca-backups")
        self.assertTrue(all((p.stat().st_mode & 0o777) == 0o600 for p in backup.iterdir()))
        # Segunda vez: nada a mudar, nenhum backup novo.
        self.assertIn("nada a mudar", self._rodar("--aplicar")[1])
        self.assertEqual(len(list((self.claude / "roteador-troca-backups").iterdir())), 1)
        codigo, saida = self._rodar("--reverter")
        self.assertEqual(codigo, 0, saida)
        self._intacto()

    def test_settings_rastreado_com_ganchos_bloqueia(self):
        subprocess.run(["git", "-C", str(self.projeto), "init", "-q"], check=True)
        subprocess.run(["git", "-C", str(self.projeto), "add", ".claude/settings.json"], check=True)
        codigo, saida = self._rodar("--aplicar")
        self.assertEqual(codigo, 1)
        self.assertIn("rastreado no git", saida)
        self._intacto()
        self.assertIn("AVISO", self._rodar()[1])  # o seco avisa e não falha
        codigo, saida = self._rodar("--aplicar", "--editar-rastreado")
        self.assertEqual(codigo, 0, saida)

    def test_recusa_pasta_nao_confiavel(self):
        self.confiar(False)
        codigo, saida = self._rodar("--aplicar")
        self.assertEqual(codigo, 1)
        self.assertIn("confiável", saida)
        self._intacto()

    def test_recusa_com_retomada_em_curso(self):
        cont = self.tmp / "cont"
        cont.mkdir()
        (cont / "estado.json").write_text(json.dumps({"sessoes": {"s9": {"situacao": "retomando"}}}),
                                          encoding="utf-8")
        codigo, saida = self._rodar("--aplicar")
        self.assertEqual(codigo, 1)
        self.assertIn("s9", saida)
        self._intacto()
        self.assertFalse((self.claude / "roteador-desligado").exists())

    def test_erro_no_meio_restaura_o_backup(self):
        original = troca.gravar_atomico
        chamadas = []

        def falha_na_unit(caminho, texto, modo=None):
            chamadas.append(caminho)
            if caminho == self.unit:
                raise OSError("disco cheio (simulado)")
            original(caminho, texto, modo)

        troca.gravar_atomico = falha_na_unit
        self.addCleanup(setattr, troca, "gravar_atomico", original)
        codigo, saida = self._rodar("--aplicar")
        self.assertEqual(codigo, 1)
        self.assertIn("troca desfeita", saida)
        self.assertIn(self.glob, chamadas)  # o global chegou a ser gravado e foi restaurado
        self._intacto()
        self.assertFalse((self.claude / "roteador-desligado").exists())

    def test_falha_no_backup_nao_deixa_o_kill_switch_ligado(self):
        original = troca.fazer_backup
        troca.fazer_backup = lambda a, m: (_ for _ in ()).throw(OSError("sem permissão (simulado)"))
        self.addCleanup(setattr, troca, "fazer_backup", original)
        self.assertEqual(self._rodar("--aplicar")[0], 1)
        self.assertFalse((self.claude / "roteador-desligado").exists())
        self._intacto()

    def test_reverter_recusa_arquivo_mudado_depois(self):
        self.assertEqual(self._rodar("--aplicar")[0], 0)
        dados = json.loads(self.glob.read_text(encoding="utf-8"))
        dados["novidade"] = True
        self.glob.write_text(troca.texto_json(dados), encoding="utf-8")
        codigo, saida = self._rodar("--reverter")
        self.assertEqual(codigo, 1)
        self.assertIn("mudaram depois da troca", saida)
        self.assertIn("novidade", self.glob.read_text(encoding="utf-8"))  # nada restaurado
        self.assertEqual(self._rodar("--reverter", "--forcar")[0], 0)
        self._intacto()

    def test_reverter_com_copia_corrompida_nao_toca_em_nada(self):
        self.assertEqual(self._rodar("--aplicar")[0], 0)
        backup = troca.ultimo_backup(self.claude / "roteador-troca-backups")
        depois = {p: _sha(p) for p in (self.glob, self.proj, self.unit)}
        next(backup.glob("*-roteador-continuidade.service")).write_text("corrompido", encoding="utf-8")
        codigo, saida = self._rodar("--reverter")
        self.assertEqual(codigo, 1)
        self.assertIn("corrompida", saida)
        self.assertEqual({p: _sha(p) for p in depois}, depois)

    def test_settings_com_outra_formatacao_e_sem_ganchos_nao_e_regravado(self):
        self.glob.write_text(json.dumps({"env": {"X": "1"}}, indent=4), encoding="utf-8")
        _, saida = self._rodar()
        self.assertNotIn(str(self.glob), saida)

    def test_kill_switch_que_ja_estava_ligado_continua_ligado(self):
        (self.claude / "roteador-desligado").touch()
        self.assertEqual(self._rodar("--aplicar")[0], 0)
        self.assertTrue((self.claude / "roteador-desligado").exists())

    def test_reverter_local_mantem_permissoes_gravadas_depois(self):
        self.assertEqual(self._rodar("--aplicar")[0], 0)
        local = json.loads(self.local.read_text(encoding="utf-8"))
        local["permissions"] = {"allow": ["Bash(ls)"]}
        self.local.write_text(troca.texto_json(local), encoding="utf-8")
        codigo, saida = self._rodar("--reverter")
        self.assertEqual(codigo, 0, saida)
        self.assertEqual(json.loads(self.local.read_text(encoding="utf-8")), {"permissions": {"allow": ["Bash(ls)"]}})
        self.assertEqual({p: _sha(p) for p in self.antes}, self.antes)

    def test_reverter_preserva_kill_switch_ligado_antes(self):
        (self.claude / "roteador-desligado").touch()
        self.assertEqual(self._rodar("--aplicar")[0], 0)
        self.assertEqual(self._rodar("--reverter")[0], 0)
        self.assertTrue((self.claude / "roteador-desligado").exists())

    def test_reverter_escolhe_o_backup_mais_recente(self):
        backups = self.claude / "roteador-troca-backups"
        for nome in ("20261224T100000000001Z-999", "20261224T100000000002Z-1000"):
            (backups / nome).mkdir(parents=True)
            (backups / nome / "manifesto.json").write_text("{}", encoding="utf-8")
        self.assertEqual(troca.ultimo_backup(backups).name, "20261224T100000000002Z-1000")

    def test_claude_json_malformado_nao_derruba(self):
        for conteudo in ('{"projects": []}', '{"projects": {"/": true}}', "[]", "não é json"):
            self.claude_json.write_text(conteudo, encoding="utf-8")
            self.assertFalse(troca.pasta_confiavel(self.claude_json, self.projeto))
        self.assertEqual(self._rodar("--status")[0], 0)

    def test_erro_do_git_nao_e_tratado_como_nao_rastreado(self):
        (self.projeto / ".git").write_text("gitdir: /caminho/que/nao/existe\n", encoding="utf-8")
        codigo, saida = self._rodar("--aplicar")
        self.assertEqual(codigo, 1)
        self.assertIn("git", saida)
        self._intacto()

    def test_status(self):
        codigo, saida = self._rodar("--status")
        self.assertEqual(codigo, 0)
        self.assertIn("6 gancho(s) manual(is)", saida)
        self.assertIn("confiança da pasta: sim", saida)


if __name__ == "__main__":
    unittest.main()
