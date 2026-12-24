"""Mede a partida do motor (M5.4): p50 e p95 de `politica`, `status-linha` e `hook`.

    python3 ferramentas/medir_partida.py <binario> [--python] [--vezes N]

Sem rede e sem classificador: a política recebe respostas gravadas do corpus e o
`hook` roda com o classificador `gravado` (`ROTEADOR_CLASSIFICADOR=gravado`) num
projeto temporário montado como no corpus. É o "hook sem Jev" do aceite do M5.4; o
"com Jev" é este número somado ao `jev_ms` da consulta HTTP, que não se mede aqui
(nenhum teste chama a API real).
`--python` mede também o motor Python, para comparar.
"""

from __future__ import annotations

import argparse
import json
import os
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "ferramentas"))
import corpus  # noqa: E402 - mesmo diretório; monta o projeto temporário do caso


def medir(comando: list[str], entrada: bytes, vezes: int, ambiente: dict | None = None,
          cwd: str | None = None) -> str:
    tempos = []
    for _ in range(vezes):
        inicio = time.perf_counter()
        subprocess.run(comando, input=entrada, capture_output=True, check=True, env=ambiente, cwd=cwd)
        tempos.append((time.perf_counter() - inicio) * 1000)
    tempos.sort()
    p95 = tempos[max(0, int(len(tempos) * 0.95) - 1)]
    return f"p50 {statistics.median(tempos):.1f} ms · p95 {p95:.1f} ms"


def main() -> int:
    p = argparse.ArgumentParser()
    p.add_argument("binario")
    p.add_argument("--python", action="store_true")
    p.add_argument("--vezes", type=int, default=40)
    a = p.parse_args()
    casos = corpus.carregar_casos()
    caso = next(c for c in casos if c["tipo"] == "politica")
    config = json.loads((REPO / "config" / "roteador.config.json").read_text(encoding="utf-8"))
    entrada = json.dumps({"config": config, "respostas": caso["respostas"], "texto": caso["texto"]}).encode()
    # Ganchos: uma mensagem que passa pela decisão inteira (catálogo, classificador gravado,
    # política, tarefa, registro) e um `Stop`, que só toca o estado da continuidade.
    ganchos = [
        ("hook UserPromptSubmit", next(c for c in casos if c["nome"] == "gancho-tarefa-nova")),
        ("hook Stop", next(c for c in casos if c["tipo"] == "gancho"
                           and c["evento"].get("hook_event_name") == "Stop")),
    ]
    # Caminho absoluto: o `hook` roda com `cwd` na pasta do projeto temporário.
    motores = [("rust", [str(Path(a.binario).resolve())])]
    if a.python:
        motores.append(("python", corpus.MOTOR_PYTHON))
    for nome, base in motores:
        print(f"{nome:6} politica     {medir(base + ['politica'], entrada, a.vezes)}")
        print(f"{nome:6} status-linha {medir(base + ['status-linha'], b'{}', a.vezes)}")
        for rotulo, caso_g in ganchos:
            with tempfile.TemporaryDirectory(prefix="roteador-partida-") as tmp:
                # Ambiente do sistema por baixo (o Windows precisa de `SYSTEMROOT`); o do caso
                # por cima mantém o classificador gravado, sem rede.
                sistema = {k: v for k, v in os.environ.items()
                           if not k.startswith(("ROTEADOR_", "CLAUDE_", "TYPESAFE_"))}
                ambiente = {**sistema, **corpus.montar_projeto(Path(tmp), caso_g)}
                evento = {"session_id": corpus.SID, "cwd": ambiente["CLAUDE_PROJECT_DIR"], **caso_g["evento"]}
                # A primeira execução migra a configuração e enche o cache do catálogo, como
                # na primeira mensagem de uma sessão; as medidas são das seguintes.
                bruto = json.dumps(evento, ensure_ascii=False).encode()
                subprocess.run(base + ["hook"], input=bruto, capture_output=True, env=ambiente,
                               cwd=ambiente["CLAUDE_PROJECT_DIR"], check=False)
                print(f"{nome:6} {rotulo:21} "
                      f"{medir(base + ['hook'], bruto, a.vezes, ambiente, ambiente['CLAUDE_PROJECT_DIR'])}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
