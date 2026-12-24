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
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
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
                 (RE_HORA, "<hora>")):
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
    a = p.parse_args()
    casos = [c for c in corpus.carregar_casos() if c["tipo"] == "gancho"]
    for extra in EXTRAS:
        extra["tipo"] = "gancho"
    casos += EXTRAS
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
    ok = diferentes == 0
    if a.concorrencia:
        ok = concorrencia(a.binario, a.concorrencia) and ok
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
