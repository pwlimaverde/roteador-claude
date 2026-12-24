"""Executor do corpus de contrato (plano 49, 4.5 e M5.3).

Cada caso de `corpus/casos.json` é sintético e escrito à mão:

- `tipo: "politica"`: entrada da política pura (`respostas`, `texto`, `anterior`,
  atalhos) → decisão. Roda `<motor> politica` com a configuração do repositório.
- `tipo: "gancho"`: estado antes (modo, tarefas, sessão do roteador, estado da
  continuidade) + evento do Claude Code + respostas gravadas do classificador →
  código de saída, saída JSON e estado depois. Roda `<motor> hook` num projeto
  temporário, sem rede e sem tocar no estado real (HOME, CLAUDE_CONFIG_DIR e o
  estado da continuidade também temporários).

O mesmo executor serve para o Python (`python3 -I python/entrada.py`) e para o
binário Rust: a paridade é comparar as duas saídas normalizadas com o
`esperado` gravado.

    python3 ferramentas/corpus.py conferir [--motor "<comando>"] [--so politica|gancho] [--casos <nomes>]
    python3 ferramentas/corpus.py gravar   [--motor "<comando>"]   # regrava `esperado` (revise o diff)
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shlex
import subprocess
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
ARQ_CASOS = REPO / "corpus" / "casos.json"
CONFIG_REPO = REPO / "config" / "roteador.config.json"
CATALOGO = REPO / "corpus" / "catalogo"
MOTOR_PYTHON = [sys.executable, "-I", str(REPO / "python" / "entrada.py")]
SID = "s1"

# Campos do registro (última linha do `decisoes.jsonl`) que entram no contrato.
CAMPOS_REGISTRO = (
    "atalho", "modo", "mensagem", "nivel_final", "modelo", "especialista", "especialista_motivo", "skill",
    "skill_motivo", "escalada", "retomar", "falha", "comando", "tarefa_id", "tarefa_motivo", "tarefa_nova",
    "injetado", "entrega_continua", "herdou_de", "regras_injetadas", "entregavel_texto",
)
RE_DATA_TAREFA = re.compile(r"T-\d{8}-(\d{4,})")
CHAVES_TEMPO = {"horario", "em", "criada_em", "atualizada_em", "detectado_em", "pedido_em", "parado_em",
                "gancho_ms", "jev_ms", "versao_motor", "versao_plugin", "maquina", "assinatura",
                "ultima_atividade", "proxima_verificacao", "primeira_deteccao", "reset_em", "atualizado_em"}


def normalizar(valor, base: str | None = None):
    """Tira o que muda a cada execução: datas, durações, versões, a data do ID da tarefa e a pasta temporária."""
    if isinstance(valor, dict):
        return {k: normalizar(v, base) for k, v in sorted(valor.items()) if k not in CHAVES_TEMPO}
    if isinstance(valor, list):
        return [normalizar(v, base) for v in valor]
    if isinstance(valor, str):
        if base:
            valor = valor.replace(base, "<base>")
        return RE_DATA_TAREFA.sub(r"T-<dia>-\1", valor)
    return valor


def _json(caminho: Path):
    try:
        return json.loads(caminho.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


def _agora() -> str:
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


# ------------------------------------------------------------------ montagem
def montar_projeto(base: Path, caso: dict) -> dict:
    """Cria projeto e estado do caso em `base`; devolve o ambiente do processo."""
    antes = caso.get("estado_antes") or {}
    projeto = base / "projeto"
    estado = projeto / ".claude" / "roteador"
    cont = base / "continuidade"
    for pasta in (estado, cont, base / "home", base / "claude"):
        pasta.mkdir(parents=True, exist_ok=True)
    config = json.loads(CONFIG_REPO.read_text(encoding="utf-8"))
    for chave, valor in (caso.get("config") or {}).items():
        config[chave] = valor
    (estado / "config.json").write_text(json.dumps(config, ensure_ascii=False), encoding="utf-8")
    (estado / "modo").write_text(antes.get("modo", "on") + "\n", encoding="utf-8")
    tarefas = antes.get("tarefas") or []
    if tarefas:
        pasta = estado / "tarefas"
        pasta.mkdir()
        indice = {"versao": 1, "contadores": {}, "tarefas": {}}
        for t in tarefas:
            t = {"estado": "em_andamento", "sessoes": [SID], "sessao_origem": SID, "subagentes": [],
                 "historico": [], "execucao_slug": None, "decisao": {}, "criada_em": _agora(),
                 "atualizada_em": _agora(), **t}
            t.setdefault("titulo", t.get("pedido", "")[:80])
            (pasta / f"{t['id']}.json").write_text(json.dumps(t, ensure_ascii=False), encoding="utf-8")
            indice["tarefas"][t["id"]] = {
                "titulo": t["titulo"], "estado": t["estado"], "sessao": SID, "sessoes": t["sessoes"],
                "especialista": t["decisao"].get("especialista"), "atualizada_em": t["atualizada_em"],
            }
        (pasta / "indice.json").write_text(json.dumps(indice, ensure_ascii=False), encoding="utf-8")
    if antes.get("sessao"):
        (estado / "sessoes").mkdir()
        (estado / "sessoes" / f"{SID}.json").write_text(json.dumps(antes["sessao"], ensure_ascii=False),
                                                     encoding="utf-8")
    if antes.get("continuidade"):
        dados = {"versao": 1, "avisos": [], "relatorios": [], **antes["continuidade"]}
        (cont / "estado.json").write_text(json.dumps(dados, ensure_ascii=False), encoding="utf-8")
    respostas = base / "respostas.json"
    if caso.get("falha_classificador"):
        respostas.write_text(json.dumps({"falha": caso["falha_classificador"]}), encoding="utf-8")
    else:
        respostas.write_text(json.dumps({"respostas": caso.get("respostas") or {}}), encoding="utf-8")
    return {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": str(base / "home"),
        "LANG": "C.UTF-8",
        "CLAUDE_PROJECT_DIR": str(projeto),
        "CLAUDE_CONFIG_DIR": str(base / "claude"),
        "ROTEADOR_CONTINUIDADE_DIR": str(cont),
        "ROTEADOR_CATALOGO": str(CATALOGO),
        "ROTEADOR_CLASSIFICADOR": "gravado",
        "ROTEADOR_RESPOSTAS": str(respostas),
        "ROTEADOR_MACHINE": "TESTE",
        "ROTEADOR_CONTINUIDADE_CLAUDE": str(base / "claude-inexistente"),
        **({"ROTEADOR_CONTINUIDADE_ORIGEM": antes["origem"]} if antes.get("origem") else {}),
        # Motor Rust fora de `<plugin>/bin`: onde está o motor Python para os comandos delegados.
        **{k: os.environ[k] for k in ("ROTEADOR_PYTHON_ENTRADA", "ROTEADOR_PYTHON_BIN") if os.environ.get(k)},
    }


def fotografar(base: Path) -> dict:
    """Estado depois, só com o que é contrato."""
    estado = base / "projeto" / ".claude" / "roteador"
    foto: dict = {}
    linhas = []
    try:
        linhas = [x for x in (estado / "decisoes.jsonl").read_text(encoding="utf-8").splitlines() if x.strip()]
    except OSError:
        pass
    if linhas:
        ultima = json.loads(linhas[-1])
        foto["registro"] = {k: ultima[k] for k in CAMPOS_REGISTRO if k in ultima}
    sessao = _json(estado / "sessoes" / f"{SID}.json")
    if sessao:
        foto["sessao"] = {k: sessao.get(k) for k in ("tarefa_corrente", "skills_indicadas") if sessao.get(k)}
        if sessao.get("ultima"):
            foto["sessao"]["ultima"] = {k: v for k, v in sessao["ultima"].items() if k in CAMPOS_REGISTRO}
    tarefas = {}
    for arquivo in sorted((estado / "tarefas").glob("T-*.json")):
        t = _json(arquivo) or {}
        tarefas[t.get("id")] = {
            "titulo": t.get("titulo"), "estado": t.get("estado"), "decisao": t.get("decisao"),
            "execucao_slug": t.get("execucao_slug"),
            "subagentes": [{k: s.get(k) for k in ("agent_id", "agent_type", "modelo", "estado", "resumo")}
                           for s in t.get("subagentes") or []],
        }
    if tarefas:
        foto["tarefas"] = tarefas
    cont = _json(base / "continuidade" / "estado.json")
    if cont and (cont.get("sessoes") or {}).get(SID):
        s = cont["sessoes"][SID]
        foto["continuidade"] = {k: s.get(k) for k in ("situacao", "tarefa_corrente", "tarefa_no_limite")
                                if s.get(k) is not None}
        if s.get("limite"):
            foto["continuidade"]["limite"] = {k: s["limite"].get(k) for k in ("erro", "tarefa_id")
                                              if s["limite"].get(k)}
    return foto


# ------------------------------------------------------------------ execução
def rodar(caso: dict, motor: list[str]) -> dict:
    if caso["tipo"] == "politica":
        config = json.loads(CONFIG_REPO.read_text(encoding="utf-8"))
        for chave, valor in (caso.get("config") or {}).items():
            config[chave] = valor
        entrada = {"config": config, **{k: caso[k] for k in (
            "respostas", "texto", "anterior", "nivel_forcado", "skill_forcada", "fase_skill", "falha") if k in caso}}
        feito = subprocess.run(motor + ["politica"], input=json.dumps(entrada, ensure_ascii=False).encode(),
                               capture_output=True, timeout=30, check=False,
                               env={"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "LANG": "C.UTF-8"})
        try:
            saida = json.loads(feito.stdout.decode("utf-8") or "null")
        except ValueError:
            saida = {"erro_saida": feito.stdout.decode("utf-8", "replace")[:300]}
        return normalizar({"codigo": feito.returncode, "decisao": saida})
    with tempfile.TemporaryDirectory(prefix="roteador-corpus-") as tmp:
        base = Path(tmp)
        ambiente = montar_projeto(base, caso)
        evento = {"session_id": SID, "cwd": ambiente["CLAUDE_PROJECT_DIR"], **caso["evento"]}
        feito = subprocess.run(motor + ["hook"], input=json.dumps(evento, ensure_ascii=False).encode(),
                               capture_output=True, timeout=60, check=False, env=ambiente,
                               cwd=ambiente["CLAUDE_PROJECT_DIR"])
        bruto = feito.stdout.decode("utf-8", "replace").strip()
        try:
            saida = json.loads(bruto) if bruto else None
        except ValueError:
            saida = {"erro_saida": bruto[:300]}
        resultado = {"codigo": feito.returncode, "saida": saida, "estado": fotografar(base)}
        if caso["evento"].get("hook_event_name") == "FileChanged" and feito.returncode == 2:
            resultado["stderr"] = feito.stderr.decode("utf-8", "replace")
        return normalizar(resultado, str(base))


def carregar_casos() -> list[dict]:
    return json.loads(ARQ_CASOS.read_text(encoding="utf-8"))["casos"]


def conferir(motor: list[str], so: str | None = None, nomes: list[str] | None = None) -> list[tuple[str, dict, dict]]:
    """Diferenças (nome, esperado, obtido); lista vazia = paridade total."""
    diferencas = []
    for caso in carregar_casos():
        if (so and caso["tipo"] != so) or (nomes and caso["nome"] not in nomes):
            continue
        obtido = rodar(caso, motor)
        if obtido != caso.get("esperado"):
            diferencas.append((caso["nome"], caso.get("esperado"), obtido))
    return diferencas


def gravar(motor: list[str]) -> int:
    dados = json.loads(ARQ_CASOS.read_text(encoding="utf-8"))
    for caso in dados["casos"]:
        caso["esperado"] = rodar(caso, motor)
    ARQ_CASOS.write_text(json.dumps(dados, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    return len(dados["casos"])


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description="corpus de contrato do roteador")
    p.add_argument("acao", choices=("conferir", "gravar"))
    p.add_argument("--motor", help="comando do motor (padrão: o Python deste repositório)")
    p.add_argument("--so", choices=("politica", "gancho"))
    p.add_argument("--casos", nargs="*")
    args = p.parse_args(argv)
    motor = shlex.split(args.motor) if args.motor else MOTOR_PYTHON
    if args.acao == "gravar":
        print(f"{gravar(motor)} casos gravados em {ARQ_CASOS}")
        return 0
    diferencas = conferir(motor, args.so, args.casos)
    total = sum(1 for c in carregar_casos() if (not args.so or c["tipo"] == args.so)
                and (not args.casos or c["nome"] in args.casos))
    for nome, esperado, obtido in diferencas:
        print(f"DIFERENTE {nome}\n  esperado: {json.dumps(esperado, ensure_ascii=False)[:600]}\n"
              f"  obtido:   {json.dumps(obtido, ensure_ascii=False)[:600]}")
    print(f"{total - len(diferencas)}/{total} casos iguais")
    return 1 if diferencas else 0


if __name__ == "__main__":
    sys.exit(main())
