"""Paridade Python x Rust dos comandos de linha de comando (plano 49, M5.3).

O corpus (`corpus.py`) cobre `politica` e `hook`; este script cobre o resto do que o
binário Rust já faz sozinho: `tarefa`, `modo`, `status-linha`, `mascarar` e os
casos de `falha` da política. Cada caso roda nos dois motores, cada um sobre uma
cópia idêntica do mesmo estado, e compara código de saída, stdout, stderr e os
arquivos de estado depois (sem os campos de horário).

    python3 ferramentas/paridade_cli.py <binario-rust>

Sem rede, sem classificador e sem tocar no estado real (projeto, HOME e
continuidade temporários).
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
PYTHON = [sys.executable, "-I", str(REPO / "python" / "entrada.py")]
CONFIG = REPO / "config" / "roteador.config.json"
RE_HORARIO = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}[^\"]*")


def montar(base: Path) -> None:
    """Projeto com configuração, duas tarefas (uma em andamento) e uma com estado desconhecido."""
    estado = base / "proj" / ".claude" / "roteador"
    (estado / "tarefas").mkdir(parents=True)
    (estado / "sessoes").mkdir()
    shutil.copy(CONFIG, base / "proj" / ".claude" / "roteador.config.json")
    agora = "2026-12-24T10:00:00+00:00"
    tarefas = {
        "T-20261224-0001": ("corrige o login do painel", "aberta", "Backend Specialist"),
        "T-20261224-0002": ("segunda tarefa", "em_andamento", None),
        "T-20261224-0003": ("tarefa de versão antiga", "pausada", None),
    }
    indice = {"versao": 1, "contadores": {"20261224": 3}, "tarefas": {}}
    for tid, (titulo, situacao, esp) in tarefas.items():
        dado = {"id": tid, "titulo": titulo, "pedido": titulo, "estado": situacao, "sessao_origem": "s1",
                "sessoes": ["s1"], "decisao": {"especialista": esp}, "criada_em": agora,
                "atualizada_em": agora, "subagentes": [], "historico": []}
        (estado / "tarefas" / f"{tid}.json").write_text(json.dumps(dado, ensure_ascii=False), encoding="utf-8")
        indice["tarefas"][tid] = {"titulo": titulo, "estado": situacao, "sessao": "s1", "sessoes": ["s1"],
                                  "especialista": esp, "atualizada_em": agora}
    (estado / "tarefas" / "indice.json").write_text(json.dumps(indice, ensure_ascii=False), encoding="utf-8")
    (estado / "sessoes" / "s1.json").write_text(json.dumps({"status": "roteador: rotina → Backend"}),
                                                encoding="utf-8")


CONFIG_DADOS = json.loads(CONFIG.read_text(encoding="utf-8"))
CASOS: list[tuple[str, list[str], str, dict | None]] = [
    # (nome, argumentos, stdin, arquivo `modo` a gravar antes ou None)
    ("tarefa listar", ["tarefa", "listar"], "", None),
    ("tarefa listar --todas", ["tarefa", "listar", "--todas"], "", None),
    ("tarefa sem ação", ["tarefa"], "", None),
    ("tarefa mostrar", ["tarefa", "mostrar", "T-20261224-0001"], "", None),
    ("tarefa mostrar inexistente", ["tarefa", "mostrar", "T-20990101-0001"], "", None),
    ("tarefa fechar", ["tarefa", "fechar", "T-20261224-0002"], "", None),
    ("tarefa fechar --abandonar", ["tarefa", "fechar", "T-20261224-0001", "--abandonar"], "", None),
    ("tarefa fechar estado desconhecido", ["tarefa", "fechar", "T-20261224-0003"], "", None),
    ("modo on", ["modo", "on"], "", None),
    ("modo off", ["modo", "off"], "", None),
    ("modo skills", ["modo", "skills"], "", None),
    ("modo status", ["modo"], "", None),
    ("modo status com ON maiúsculo", ["modo"], "", {"modo": "ON\n"}),
    ("status-linha com sessão", ["status-linha"], json.dumps({"session_id": "s1"}), None),
    ("status-linha sem sessão", ["status-linha"], "{}", None),
    ("status-linha sessão inválida", ["status-linha"], json.dumps({"session_id": "../x"}), None),
    ("mascarar", ["mascarar"], "usa token=abc123 e sk-ant-api03-" + "x" * 40 + " no header\n", None),
    ("politica falha texto", ["politica"], json.dumps({"config": CONFIG_DADOS, "falha": "timeout"}), None),
    ("politica falha booleana", ["politica"], json.dumps({"config": CONFIG_DADOS, "falha": True}), None),
    ("politica falha com skill", ["politica"],
     json.dumps({"config": CONFIG_DADOS, "falha": "http_500", "skill_forcada": "code-review"}), None),
    ("politica falha com fase", ["politica"],
     json.dumps({"config": CONFIG_DADOS, "falha": "timeout", "fase_skill": "prevc-planning"}), None),
]


def fotografar(estado: Path) -> dict:
    """Arquivos de estado depois, sem horários."""
    foto = {}
    for arquivo in sorted(estado.rglob("*")):
        if arquivo.is_file() and not arquivo.name.endswith(".lock"):
            foto[str(arquivo.relative_to(estado))] = RE_HORARIO.sub("<horario>", arquivo.read_text(encoding="utf-8"))
    return foto


def rodar(motor: list[str], args: list[str], stdin: str, extra: dict | None, base: Path) -> dict:
    montar(base)
    estado = base / "proj" / ".claude" / "roteador"
    for nome, conteudo in (extra or {}).items():
        (estado / nome).write_text(conteudo, encoding="utf-8")
    ambiente = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"), "LANG": "C.UTF-8", "HOME": str(base / "home"),
        "CLAUDE_PROJECT_DIR": str(base / "proj"), "CLAUDE_CONFIG_DIR": str(base / "claude"),
        "ROTEADOR_CONTINUIDADE_DIR": str(base / "cont"), "ROTEADOR_MACHINE": "TESTE",
        "ROTEADOR_CATALOGO": str(REPO / "corpus" / "catalogo"),
    }
    feito = subprocess.run(motor + args, input=stdin.encode(), capture_output=True, timeout=30, check=False,
                           env=ambiente, cwd=base / "proj")
    saida = RE_HORARIO.sub("<horario>", feito.stdout.decode("utf-8", "replace"))
    # A idade relativa ("há 3 h") depende do relógio; os dois motores rodam no mesmo segundo,
    # mas um caso pode cruzar a virada do minuto.
    saida = re.sub(r"há \d+ (min|h|d)", r"há N \1", saida)
    if args[:1] == ["politica"]:
        saida = json.dumps(json.loads(saida or "null"), sort_keys=True, ensure_ascii=False)
    return {"codigo": feito.returncode, "stdout": saida, "stderr": feito.stderr.decode("utf-8", "replace").strip(),
            "estado": fotografar(estado)}


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    rust = [sys.argv[1]]
    diferentes = 0
    for nome, args, stdin, extra in CASOS:
        with tempfile.TemporaryDirectory(prefix="roteador-par-") as a, \
                tempfile.TemporaryDirectory(prefix="roteador-par-") as b:
            py = rodar(PYTHON, args, stdin, extra, Path(a))
            rs = rodar(rust, args, stdin, extra, Path(b))
        # O texto do erro de transição é o mesmo; o Python o leva como exceção, o Rust como
        # mensagem: compara-se só o código de saída e o estado nesse caso.
        if py["codigo"] != 0 and rs["codigo"] != 0 and args[:2] == ["tarefa", "fechar"]:
            py["stderr"] = rs["stderr"] = ""
        if py == rs:
            continue
        diferentes += 1
        print(f"DIFERENTE {nome}")
        for chave in ("codigo", "stdout", "stderr", "estado"):
            if py[chave] != rs[chave]:
                print(f"  {chave}:\n    python: {json.dumps(py[chave], ensure_ascii=False)[:500]}\n"
                      f"    rust:   {json.dumps(rs[chave], ensure_ascii=False)[:500]}")
    print(f"{len(CASOS) - diferentes}/{len(CASOS)} casos iguais")
    return 1 if diferentes else 0


if __name__ == "__main__":
    sys.exit(main())
