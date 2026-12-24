"""Paridade de arquivos do `hook` (plano 49, porte H1–H7): Python x Rust, byte a byte.

Roda cada caso de gancho do corpus, e os casos extras abaixo (despertar com código 2,
relatórios, avisos, regras no início, fase PREVC, modo `continuacao`, limite com reset
no texto), nos dois motores, cada um sobre uma cópia idêntica do estado, e compara o
código de saída, o stdout, o stderr e TODOS os arquivos gerados (conteúdo e permissão),
trocando só datas ISO, horas locais, durações, versões e a pasta temporária. O corpus
(`corpus.py`) confere o contrato; este script confere que os arquivos dos dois motores
são trocáveis durante a convivência.

    python3 ferramentas/paridade_arquivos.py <binario-rust> [--concorrencia N]

`--concorrencia N` roda também N ganchos em paralelo, metade em cada motor, sobre o mesmo
estado da continuidade, e confere que nenhuma gravação se perdeu (mesma trava `flock`).
Sem rede e sem classificador (respostas gravadas).

Também compara os comandos fora do gancho (casos `CLI` abaixo): `verificar` (agendador da
continuidade, com um `claude` falso que grava os argumentos e devolve uma resposta pronta,
inclusive o trabalhador destacado) e `instalar` (projeto e os três agendadores num destino
temporário, nunca com `--aplicar`). No `instalar`, a única diferença aceita é a intencional:
o agendador do Rust chama o próprio binário (`<binário> verificar`) e não grava
`ROTEADOR_PYTHON`; as duas formas viram `<exe>` antes da comparação.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "ferramentas"))
import corpus  # noqa: E402

RE_ISO = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}[+-]\d{2}:\d{2}")
RE_MS = re.compile(r'"(gancho_ms|jev_ms|assinatura)": [0-9.e+-]+')
# A versão do plugin vem do manifesto ao lado de cada motor (o binário de teste não fica em `<plugin>/bin`).
RE_VER = re.compile(r', "(versao_motor|versao_plugin)": "[^"]*"')
RE_TAREFA = re.compile(r"T-\d{8}-")
RE_HORA = re.compile(r"\d{2}/\d{2} \d{2}:\d{2}")
RE_PID = re.compile(r'("(?:pid|retomada_pid)": |trabalhador )\d+')
RE_REL_ID = re.compile(r"-\d{14}-")

AGORA = datetime.now(timezone.utc)
def iso(delta_min=0):
    return (AGORA + timedelta(minutes=delta_min)).isoformat(timespec="seconds")

REL = {"id": "r1", "destino": "s1", "cwd": None, "em": iso(-5), "texto": "Relatório: tudo feito.\nlinha 2",
       "entregue_em": None}

EXTRAS = [
    {"nome": "x-despertar", "estado_antes": {"continuidade": {"sessoes": {"s1": {
        "sid": "s1", "situacao": "concluida", "tentativas": 0, "historico": [], "atualizado_em": iso(-1)}},
        "relatorios": [REL]}},
     "evento": {"hook_event_name": "FileChanged", "file_path": "/qualquer/sinais/s1", "event": "change"}},
    {"nome": "x-despertar-unlink", "estado_antes": {"continuidade": {"sessoes": {"s1": {
        "sid": "s1", "situacao": "concluida", "atualizado_em": iso(-1)}}, "relatorios": [REL]}},
     "evento": {"hook_event_name": "FileChanged", "file_path": "/q/sinais/s1", "event": "unlink"}},
    {"nome": "x-sessionstart-relatorio-execucao", "estado_antes": {"continuidade": {"sessoes": {}, "relatorios": [REL],
        "avisos": [{"em": iso(-3), "cwd": None, "texto": "sessão parou", "entregue": False}]}},
     "execucoes": {"minha-tarefa": {"slug": "minha-tarefa", "situacao": "em_andamento", "passo_concluido": "push",
                                    "proximo_passo": "ci_branch", "branch": "feature/x", "atualizado_em": iso(-2)},
                   "outra": {"slug": "outra", "situacao": "aguardando_dono", "passo_concluido": "relatorio",
                             "branch": "feature/y", "atualizado_em": iso(-9)}},
     "evento": {"hook_event_name": "SessionStart", "source": "startup"}},
    {"nome": "x-sessionstart-regras-inicio", "config": {"regras": {"no_inicio": True}},
     "evento": {"hook_event_name": "SessionStart", "source": "compact"}},
    {"nome": "x-ups-regras-inicio-skills", "config": {"regras": {"no_inicio": True}},
     "estado_antes": {"modo": "skills"}, "respostas": {"skill": {"choice": "documentation", "confidence": 0.95,
                                                                  "probabilities": {"documentation": 0.95}}},
     "evento": {"hook_event_name": "UserPromptSubmit", "prompt": "escreve o runbook de deploy"}},
    {"nome": "x-ups-relatorio-pendente", "estado_antes": {"continuidade": {"sessoes": {"s1": {
        "sid": "s1", "situacao": "concluida", "atualizado_em": iso(-1)}}, "relatorios": [REL]}},
     "respostas": {"nivel": {"choice": "simples", "confidence": 0.9}},
     "evento": {"hook_event_name": "UserPromptSubmit", "prompt": "e aí, como ficou?"}},
    {"nome": "x-stop-confirma", "estado_antes": {"continuidade": {"sessoes": {"s1": {
        "sid": "s1", "situacao": "em_andamento", "atualizado_em": iso(-1)}},
        "relatorios": [dict(REL, entregue_pendente_em=iso(-1), entregue_a="s1")]}},
     "evento": {"hook_event_name": "Stop"}},
    {"nome": "x-stopfailure-acordada", "estado_antes": {"continuidade": {"sessoes": {"s1": {
        "sid": "s1", "situacao": "acordada", "despertar_ids": ["r1"], "despertar_em": iso(-1), "atualizado_em": iso(-1)}},
        "relatorios": [dict(REL, entregue_pendente_em=iso(-1), entregue_a="s1", despertares=1)]}},
     "evento": {"hook_event_name": "StopFailure", "error": "rate_limit"}},
    {"nome": "x-stopfailure-reset-texto", "estado_antes": {"continuidade": {"sessoes": {"s1": {
        "sid": "s1", "situacao": "em_andamento", "tentativas": 0, "historico": [], "pedido": "corrige o bug do worker", "pedido_em": iso(-30),
        "ultimo_despacho": {"agent_id": "a1", "subagent_type": "Bug Fixer", "model": "opus", "em": iso(-20)},
        "atualizado_em": iso(-1)}}}},
     "evento": {"hook_event_name": "StopFailure", "error": "rate_limit",
                "error_details": "You've hit your limit · resets 3:45pm (America/Sao_Paulo)"}},
    {"nome": "x-notification-retomada-nativa", "estado_antes": {"continuidade": {"sessoes": {"s1": {
        "sid": "s1", "situacao": "limite", "historico": [], "atualizado_em": iso(-1)}}}},
     "evento": {"hook_event_name": "Notification", "notification_type": "quota_auto_resume_fired"}},
    {"nome": "x-sessionstart-resume-assumida", "estado_antes": {"continuidade": {"sessoes": {"s1": {
        "sid": "s1", "situacao": "limite", "historico": [], "proxima_verificacao": iso(30), "atualizado_em": iso(-1)}}}},
     "evento": {"hook_event_name": "SessionStart", "source": "resume"}},
    {"nome": "x-ups-modo-continuacao", "config": {"tarefas": {"modo": "continuacao"}},
     "estado_antes": {"sessao": {"sid": "s1", "ultima": {"horario": iso(-10), "mensagem": "cria a tela X",
                                                          "nivel_final": "rotina", "especialista": "Frontend Specialist",
                                                          "skill": None}}},
     "respostas": {"nivel": {"choice": "rotina", "confidence": 0.9}, "continuacao": {"noul": 0.92},
                   "especialista": {"choice": "Frontend Specialist", "confidence": 0.9}},
     "evento": {"hook_event_name": "UserPromptSubmit", "prompt": "pode commitar"}},
    {"nome": "x-ups-stub-skill", "evento": {"hook_event_name": "UserPromptSubmit",
                                           "prompt": "<!-- gerado -->\n<!-- stub-skill:code-review -->\nrevise"}},
    {"nome": "x-ups-prevc", "prevc": "P", "config": {"fase_para_skill": {"P": "documentation"}},
     "respostas": {"nivel": {"choice": "rotina", "confidence": 0.9}},
     "evento": {"hook_event_name": "UserPromptSubmit", "prompt": "planeja a próxima fase do projeto"}},
    {"nome": "x-posttool-agent-tarefa", "estado_antes": {"sessao": {"sid": "s1", "tarefa_corrente": "T-20261224-0001"},
        "tarefas": [{"id": "T-20261224-0001", "pedido": "investiga o worker", "decisao": {"especialista": "Bug Fixer"}}]},
     "evento": {"hook_event_name": "PostToolUse", "tool_name": "Agent", "tool_use_id": "tu1",
                "tool_input": {"subagent_type": "Bug Fixer", "model": "opus", "description": "investigar"},
                "tool_response": {"agentId": "ag9", "status": "async_launched"}}},
    {"nome": "x-ups-falha-classificador", "falha_classificador": "timeout",
     "estado_antes": {"sessao": {"sid": "s1", "tarefa_corrente": "T-20261224-0001"},
        "tarefas": [{"id": "T-20261224-0001", "pedido": "investiga o worker"}]},
     "evento": {"hook_event_name": "UserPromptSubmit", "prompt": "continua"}},
    {"nome": "x-ups-entrega-com-execucao", "respostas": {"nivel": {"choice": "rotina", "confidence": 0.9},
                                                          "entregavel_texto": {"noul": 0.8}},
     "execucoes": {"exec-ativa": {"slug": "exec-ativa", "situacao": "em_andamento", "passo_concluido": "push"}},
     "evento": {"hook_event_name": "UserPromptSubmit", "prompt": "e o pipeline?"}},
]


def montar_extras(base: Path, caso: dict, amb: dict) -> None:
    estado = base / "projeto" / ".claude" / "roteador"
    for slug, dados in (caso.get("execucoes") or {}).items():
        (estado / "execucao").mkdir(exist_ok=True)
        (estado / "execucao" / f"{slug}.json").write_text(json.dumps(dados), encoding="utf-8")
    if caso.get("prevc"):
        cat = base / "catalogo"
        shutil.copytree(corpus.CATALOGO, cat)
        (cat / "workflow").mkdir(exist_ok=True)
        (cat / "workflow" / "status.yaml").write_text(
            f"project:\n  current_phase: {caso['prevc']}\nphases:\n  {caso['prevc']}:\n    status: in_progress\n",
            encoding="utf-8")
        amb["ROTEADOR_CATALOGO"] = str(cat)


def montar(base: Path, caso: dict) -> dict:
    amb = corpus.montar_projeto(base, caso)
    estado = base / "projeto" / ".claude" / "roteador"
    for slug, dados in (caso.get("execucoes") or {}).items():
        (estado / "execucao").mkdir(exist_ok=True)
        (estado / "execucao" / f"{slug}.json").write_text(json.dumps(dados), encoding="utf-8")
    if caso.get("prevc"):
        cat = base / "catalogo"
        shutil.copytree(corpus.CATALOGO, cat)
        (cat / "workflow").mkdir(exist_ok=True)
        (cat / "workflow" / "status.yaml").write_text(
            f"project:\n  current_phase: {caso['prevc']}\nphases:\n  {caso['prevc']}:\n    status: in_progress\n",
            encoding="utf-8")
        amb["ROTEADOR_CATALOGO"] = str(cat)
    return amb


def limpar(texto: str, base: Path) -> str:
    for r, s in ((RE_ISO, "<iso>"), (RE_MS, r'"\1": <n>'), (RE_VER, ""), (RE_TAREFA, "T-<dia>-"),
                 (RE_HORA, "<hora>"), (RE_PID, r"\1<pid>"), (RE_REL_ID, "-<carimbo>-")):
        texto = r.sub(s, texto)
    return texto.replace(str(base), "<base>")


def rodar(caso: dict, motor: list[str]) -> tuple:
    with tempfile.TemporaryDirectory(prefix="roteador-arq-") as tmp:
        base = Path(tmp)
        amb = montar(base, caso)
        evento = {"session_id": corpus.SID, "cwd": amb["CLAUDE_PROJECT_DIR"], **caso["evento"]}
        feito = subprocess.run(motor + ["hook"], input=json.dumps(evento, ensure_ascii=False).encode(),
                               capture_output=True, timeout=60, env=amb, cwd=amb["CLAUDE_PROJECT_DIR"], check=False)
        arquivos = {}
        for p in sorted(base.rglob("*")):
            if p.is_file() and not p.name.endswith(".lock"):
                arquivos[str(p.relative_to(base))] = (oct(p.stat().st_mode & 0o777),
                                                      limpar(p.read_text(encoding="utf-8", errors="replace"), base))
        saida = limpar(feito.stdout.decode("utf-8", "replace"), base)
        # O texto de uso cita o programa (`entrada.py` x `roteador`).
        erro = limpar(feito.stderr.decode("utf-8", "replace"), base).replace("entrada.py hook", "roteador hook")
        return feito.returncode, saida, erro, arquivos


# ------------------------------------------------------------------ comandos fora do gancho
# `claude` falso da retomada: grava argumentos, pasta e variáveis da retomada e devolve a
# resposta de `claude-resposta.json` (saída JSON, stderr e código).
CLAUDE_FALSO = """#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
base = Path(os.environ["CLAUDE_FALSO_BASE"])
n = len(list(base.glob("claude-chamada-*.json")))
(base / f"claude-chamada-{n}.json").write_text(json.dumps({
    "argv": sys.argv[1:], "cwd": os.getcwd(),
    "origem": os.environ.get("ROTEADOR_CONTINUIDADE_ORIGEM"),
    "espera": os.environ.get("CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS")}, ensure_ascii=False, indent=1),
    encoding="utf-8")
resp = json.loads((base / "claude-resposta.json").read_text(encoding="utf-8"))
sys.stderr.write(resp.get("stderr", ""))
if resp.get("saida") is not None:
    print("linha que não é JSON")
    print(json.dumps(resp["saida"], ensure_ascii=False))
sys.exit(resp.get("codigo", 0))
"""


def _pid_morto() -> int:
    p = subprocess.Popen(["true"])
    p.wait()
    return p.pid


PID_MORTO = _pid_morto()
PID_VIVO = os.getpid()


def sessao(sid: str = "s1", **extra) -> dict:
    s = {"sid": sid, "situacao": "limite", "tentativas": 0, "historico": [], "cwd": "<proj>",
         "pedido": "corrige o bug do worker", "primeira_deteccao": iso(-30),
         "limite": {"erro": "rate_limit", "detectado_em": iso(-30)}, "proxima_verificacao": iso(-1),
         "atualizado_em": iso(-1)}
    s.update(extra)
    return s


OK = {"codigo": 0, "saida": {"type": "result", "subtype": "success", "is_error": False,
                             "result": "Resultado da retomada automática: tudo feito.\nlinha 2", "session_id": "s1"}}
CFG = {"retomada_destacada": False}

CLI = [
    {"nome": "v-seco", "args": ["verificar", "--seco"], "resposta": OK, "continuidade": {"sessoes": {
        "s1": sessao(), "s2": sessao("s2", proxima_verificacao=iso(30)),
        "s3": sessao("s3", situacao="retomando", retomada_pid=PID_MORTO, retomada_iniciada_em=iso(-10))}}},
    {"nome": "v-ok", "args": ["verificar"], "resposta": OK, "continuidade": {"sessoes": {"s1": sessao()}}},
    {"nome": "v-ok-com-tarefa", "args": ["verificar"], "resposta": OK, "config_cont": {"permissao": "bypassPermissions"},
     "continuidade": {"sessoes": {"s1": sessao(limite={"erro": "rate_limit", "detectado_em": iso(-30),
                                                       "tarefa_id": "T-20261224-0001"})}},
     "estado_antes": {"tarefas": [{"id": "T-20261224-0001", "pedido": "investiga o worker",
                                   "decisao": {"especialista": "Bug Fixer", "modelo": "opus", "skill": "bug-investigation"},
                                   "subagentes": [{"agent_id": "ag1", "agent_type": "Bug Fixer", "modelo": "opus",
                                                   "estado": "parado"}]}]}},
    {"nome": "v-limite-de-novo", "args": ["verificar"], "continuidade": {"sessoes": {"s1": sessao(tentativas=1)}},
     "resposta": {"codigo": 1, "saida": {"type": "result", "is_error": True,
                                         "result": "You've hit your limit · resets 3:45pm (America/Sao_Paulo)"}}},
    {"nome": "v-falha-definitiva", "args": ["verificar"], "continuidade": {"sessoes": {"s1": sessao()}},
     "resposta": {"codigo": 1, "saida": None, "stderr": "Error: No conversation found with session ID: s1\n"}},
    {"nome": "v-sem-claude", "args": ["verificar"], "sem_claude": True, "resposta": OK,
     "continuidade": {"sessoes": {"s1": sessao()}}},
    {"nome": "v-recupera-pid-morto", "args": ["verificar"], "resposta": OK, "continuidade": {"sessoes": {
        "s1": sessao(situacao="retomando", tentativas=1, retomada_pid=PID_MORTO, retomada_iniciada_em=iso(-10))}}},
    {"nome": "v-vagas-esgotadas", "args": ["verificar"], "resposta": OK, "config_cont": {"max_retomadas_paralelas": 1},
     "continuidade": {"sessoes": {"s1": sessao(), "s2": sessao(
         "s2", situacao="retomando", retomada_pid=PID_VIVO, retomada_iniciada_em=iso(-5))}}},
    {"nome": "v-abandona-tentativas", "args": ["verificar"], "resposta": OK,
     "continuidade": {"sessoes": {"s1": sessao(tentativas=6)}}},
    {"nome": "v-abandona-diretorio", "args": ["verificar"], "resposta": OK,
     "continuidade": {"sessoes": {"s1": sessao(cwd="/nao/existe/mais")}}},
    {"nome": "v-fork-relatorio", "args": ["verificar"], "viva": {"entrypoint": "sdk-cli", "name": "minha sessão"},
     "resposta": {"codigo": 0, "saida": dict(OK["saida"], session_id="s9")},
     "continuidade": {"sessoes": {"s1": sessao(transcript="<base>/t/s1.jsonl")}}},
    {"nome": "v-interativa-carencia", "args": ["verificar"], "viva": {"entrypoint": "cli"}, "resposta": OK,
     "continuidade": {"sessoes": {"s1": sessao()}}},
    {"nome": "v-execucao-nao-encaminhada", "args": ["verificar"], "resposta": OK,
     "continuidade": {"sessoes": {"s1": sessao()}},
     "execucoes": {"minha-tarefa": {"slug": "minha-tarefa", "situacao": "em_andamento", "session_id": "s1",
                                    "passo_concluido": "push", "proximo_passo": "ci_branch", "branch": "feature/x",
                                    "pedido": "corrige o worker", "grupo": {"slug": "plano-x", "especialista": "Bug Fixer",
                                                                            "modelo": "opus"},
                                    "atualizado_em": iso(-40)}}},
    {"nome": "v-relatorio-devolvido", "args": ["verificar"], "resposta": OK, "continuidade": {"sessoes": {},
        "relatorios": [dict(REL, entregue_pendente_em=iso(-40), entregue_a="s1")]}},
    {"nome": "v-kill-switch", "args": ["verificar"], "desligado": True, "resposta": OK,
     "continuidade": {"sessoes": {"s1": sessao()}}},
    {"nome": "v-sessao-uso", "args": ["verificar", "--sessao"], "resposta": OK,
     "continuidade": {"sessoes": {"s1": sessao()}}},
    {"nome": "v-trabalhador-sessao", "args": ["verificar", "--sessao", "s1"], "resposta": OK,
     "continuidade": {"sessoes": {"s1": sessao()}}},
    {"nome": "v-trabalhador-destacado", "args": ["verificar"], "resposta": OK, "esperar": "s1",
     "config_cont": {"retomada_destacada": True}, "continuidade": {"sessoes": {"s1": sessao()}}},
    {"nome": "i-projeto", "args": ["instalar", "--projeto", "<base>/novo"], "novo": True},
    {"nome": "i-projeto-dotcontext", "args": ["instalar", "--projeto", "<base>/novo"], "novo": "dotcontext"},
    {"nome": "i-projeto-mantido", "args": ["instalar", "--projeto", "<base>/projeto"]},
    {"nome": "i-systemd", "args": ["instalar", "--projeto", "<base>/novo", "--agendador", "systemd", "--usuario",
                                   "--destino-agendador", "<base>/ag", "--intervalo-min", "7"], "novo": True},
    {"nome": "i-cron", "args": ["instalar", "--agendador=cron", "--destino-agendador", "<base>/ag"]},
    {"nome": "i-schtasks", "args": ["instalar", "--agendador", "schtasks", "--destino-agendador", "<base>/ag"]},
    {"nome": "i-remover", "args": ["instalar", "--remover-agendador", "cron", "--destino-agendador", "<base>/ag"],
     "arquivos": {"ag/roteador-continuidade.cron": "linha antiga\n"}},
    {"nome": "i-sem-argumento", "args": ["instalar"]},
    {"nome": "i-intervalo", "args": ["instalar", "--projeto", "<base>/projeto", "--intervalo-min", "0"]},
    {"nome": "i-escolha", "args": ["instalar", "--agendador", "upstart"]},
    {"nome": "i-projeto-inexistente", "args": ["instalar", "--projeto", "<base>/nada"]},
]


def _ler(p: Path) -> str:
    dados = p.read_bytes()
    if dados.startswith(b"\xff\xfe"):
        return "utf-16: " + dados.decode("utf-16")
    return dados.decode("utf-8", "replace")


def montar_cli(base: Path, caso: dict) -> dict:
    amb = montar(base, caso)
    projeto = Path(amb["CLAUDE_PROJECT_DIR"])
    cont = base / "continuidade"
    if "continuidade" in caso:
        dados = {"versao": 1, "avisos": [], "relatorios": [], **caso["continuidade"]}
        texto = json.dumps(dados, ensure_ascii=False).replace("<proj>", str(projeto)).replace("<base>", str(base))
        (cont / "estado.json").write_text(texto, encoding="utf-8")
        (cont / "config.json").write_text(json.dumps({**CFG, **(caso.get("config_cont") or {})}), encoding="utf-8")
    falso = base / "claude-falso"
    falso.write_text(CLAUDE_FALSO, encoding="utf-8")
    falso.chmod(0o755)
    amb["ROTEADOR_CONTINUIDADE_CLAUDE"] = str(base / "nao-existe" if caso.get("sem_claude") else falso)
    amb["CLAUDE_FALSO_BASE"] = str(base)
    (base / "claude-resposta.json").write_text(json.dumps(caso.get("resposta") or {}), encoding="utf-8")
    if caso.get("viva"):
        (base / "claude" / "sessions").mkdir(parents=True, exist_ok=True)
        (base / "claude" / "sessions" / "1.json").write_text(
            json.dumps({"sessionId": "s1", "pid": PID_VIVO, **caso["viva"]}), encoding="utf-8")
    if caso.get("desligado"):
        (base / "claude" / "roteador-desligado").write_text("", encoding="utf-8")
    if caso.get("novo"):
        (base / "novo").mkdir()
        if caso["novo"] == "dotcontext":
            (base / "novo" / ".context" / "skills").mkdir(parents=True)
            (base / "novo" / ".context" / "workflow").mkdir(parents=True)
    for nome, texto in (caso.get("arquivos") or {}).items():
        (base / nome).parent.mkdir(parents=True, exist_ok=True)
        (base / nome).write_text(texto, encoding="utf-8")
    return amb


def _esperar_trabalhador(base: Path, sid: str) -> None:
    """O trabalhador destacado roda depois que o verificador sai: espera ele soltar a sessão."""
    arq = base / "continuidade" / "estado.json"
    limite = time.monotonic() + 60
    while time.monotonic() < limite:
        try:
            s = json.loads(arq.read_text(encoding="utf-8"))["sessoes"].get(sid) or {}
        except (OSError, ValueError):
            s = {}
        if s.get("situacao") not in ("limite", "retomando") and "retomada_pid" not in s:
            time.sleep(0.5)
            return
        time.sleep(0.2)


def _exe(motor: list[str]) -> list[str]:
    """Como cada motor se grava no agendador (a diferença intencional do porte)."""
    if motor == corpus.MOTOR_PYTHON:
        entrada = str(REPO / "python" / "entrada.py")
        return [f"{shlex.quote(sys.executable)} {shlex.quote(entrada)}", f"{sys.executable} {entrada}"]
    return [shlex.quote(str(Path(motor[0]).resolve())), str(Path(motor[0]).resolve())]


RE_ENV_PYTHON = (re.compile(r'\nEnvironment="ROTEADOR_PYTHON=[^"\n]*"'), re.compile(r" ROTEADOR_PYTHON=\S+"),
                 re.compile(r' &amp;&amp; set "ROTEADOR_PYTHON=[^"]*"'))


def limpar_cli(texto: str, base: Path, motor: list[str]) -> str:
    for exe in _exe(motor):
        texto = texto.replace(exe, "<exe>")
    for r in RE_ENV_PYTHON:
        texto = r.sub("", texto)
    # A raiz do plugin de cada motor (o `execucao.py` citado na instrução); a do binário
    # primeiro, porque no CI ela fica dentro do repositório.
    if motor != corpus.MOTOR_PYTHON:
        texto = texto.replace(str(Path(motor[0]).resolve().parent.parent), "<plugin>")
    texto = texto.replace(str(REPO), "<plugin>")
    return _sem_aspas_escolha(limpar(texto, base).replace("entrada.py", "roteador"))


RE_ESCOLHA = re.compile(r"\(choose from ([^)]*)\)")


def _sem_aspas_escolha(texto: str) -> str:
    """Tira as aspas das opções em `(choose from ...)`.

    O argparse mudou o estilo entre versões do Python (3.12.3 cita com aspas, as mais
    novas não); o binário segue uma forma fixa. O texto das opções continua comparado.
    """
    return RE_ESCOLHA.sub(lambda m: "(choose from " + m.group(1).replace("'", "") + ")", texto)


def rodar_cli(caso: dict, motor: list[str]) -> tuple:
    with tempfile.TemporaryDirectory(prefix="roteador-cli-") as tmp:
        base = Path(tmp)
        amb = montar_cli(base, caso)
        args = [a.replace("<base>", str(base)) for a in caso["args"]]
        feito = subprocess.run(motor + args, input=b"", capture_output=True, timeout=120, env=amb,
                               cwd=amb["CLAUDE_PROJECT_DIR"], check=False)
        if caso.get("esperar"):
            _esperar_trabalhador(base, caso["esperar"])
        arquivos = {}
        for p in sorted(base.rglob("*")):
            if p.is_file() and not p.name.endswith(".lock") and p.name not in ("claude-falso", "claude-resposta.json"):
                arquivos[str(p.relative_to(base))] = (oct(p.stat().st_mode & 0o777), limpar_cli(_ler(p), base, motor))
        saida = limpar_cli(feito.stdout.decode("utf-8", "replace"), base, motor)
        erro = limpar_cli(feito.stderr.decode("utf-8", "replace"), base, motor)
        return feito.returncode, saida, erro, arquivos


def concorrencia(rust: str, n: int) -> bool:
    with tempfile.TemporaryDirectory(prefix="roteador-conc-") as tmp:
        base = Path(tmp)
        proj = base / "p"
        (proj / ".claude" / "roteador").mkdir(parents=True)
        shutil.copy(corpus.CONFIG_REPO, proj / ".claude" / "roteador" / "config.json")
        amb = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": str(base), "CLAUDE_PROJECT_DIR": str(proj),
               "CLAUDE_CONFIG_DIR": str(base / "c"), "ROTEADOR_CONTINUIDADE_DIR": str(base / "cont"),
               "ROTEADOR_MACHINE": "TESTE", "ROTEADOR_CATALOGO": str(corpus.CATALOGO)}
        procs = []
        for i in range(n):
            motor = corpus.MOTOR_PYTHON if i % 2 else [rust]
            ev = {"hook_event_name": "Stop" if i % 3 else "PreToolUse", "session_id": f"s{i}", "cwd": str(proj),
                  "tool_name": "Agent", "tool_use_id": f"t{i}", "tool_input": {"subagent_type": "X"}}
            p = subprocess.Popen(motor + ["hook"], stdin=subprocess.PIPE, env=amb, stdout=subprocess.DEVNULL,
                                 stderr=subprocess.DEVNULL)
            p.stdin.write(json.dumps(ev).encode())
            p.stdin.close()
            procs.append(p)
        codigos = {p.wait() for p in procs}
        estado = json.loads((base / "cont" / "estado.json").read_text(encoding="utf-8"))
        erros = [x for x in (base / "cont" / "log.jsonl").read_text(encoding="utf-8").splitlines()
                 if "erro_gancho" in x]
        ok = len(estado["sessoes"]) == n and not erros and codigos == {0}
        print(f"concorrência: {len(estado['sessoes'])}/{n} sessões gravadas, {len(erros)} erro(s), códigos {codigos}")
        return ok


def main() -> int:
    p = argparse.ArgumentParser(description="paridade de arquivos do hook (Python x Rust)")
    p.add_argument("binario")
    p.add_argument("--concorrencia", type=int, default=0)
    p.add_argument("--so", choices=("gancho", "cli"), help="só os casos de gancho ou só os da CLI")
    a = p.parse_args()
    a.binario = str(Path(a.binario).resolve())
    casos = [c for c in corpus.carregar_casos() if c["tipo"] == "gancho"]
    for extra in EXTRAS:
        extra["tipo"] = "gancho"
    casos += EXTRAS
    if a.so == "cli":
        casos = []
    diferentes = 0
    for caso in casos:
        py, rs = rodar(caso, corpus.MOTOR_PYTHON), rodar(caso, [a.binario])
        if py == rs:
            continue
        diferentes += 1
        print(f"DIFERENTE {caso['nome']}")
        if py[:3] != rs[:3]:
            print(f"  saída:\n    python: {py[:3]!r:.800}\n    rust:   {rs[:3]!r:.800}")
        for nome in sorted(set(py[3]) | set(rs[3])):
            if py[3].get(nome) != rs[3].get(nome):
                print(f"  {nome}:\n    python: {py[3].get(nome)!r:.800}\n    rust:   {rs[3].get(nome)!r:.800}")
    print(f"{len(casos) - diferentes}/{len(casos)} casos com arquivos idênticos")
    dif_cli = 0
    for caso in ([] if a.so == "gancho" else CLI):
        py, rs = rodar_cli(caso, corpus.MOTOR_PYTHON), rodar_cli(caso, [a.binario])
        if py == rs:
            continue
        dif_cli += 1
        print(f"DIFERENTE {caso['nome']}")
        if py[:3] != rs[:3]:
            print(f"  saída:\n    python: {py[:3]!r:.1500}\n    rust:   {rs[:3]!r:.1500}")
        for nome in sorted(set(py[3]) | set(rs[3])):
            if py[3].get(nome) != rs[3].get(nome):
                print(f"  {nome}:\n    python: {py[3].get(nome)!r:.1500}\n    rust:   {rs[3].get(nome)!r:.1500}")
    total_cli = 0 if a.so == "gancho" else len(CLI)
    print(f"{total_cli - dif_cli}/{total_cli} casos de verificar/instalar com saída e arquivos idênticos")
    ok = diferentes == 0 and dif_cli == 0
    if a.concorrencia:
        ok = concorrencia(a.binario, a.concorrencia) and ok
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
