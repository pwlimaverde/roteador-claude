"""Mede a partida do motor (M5.4): p50 e p95 de `politica` e `status-linha`.

    python3 ferramentas/medir_partida.py <binario> [--python] [--vezes N]

Sem rede e sem classificador: a política recebe respostas gravadas do corpus.
`--python` mede também o motor Python, para comparar.
"""

from __future__ import annotations

import argparse
import json
import statistics
import subprocess
import sys
import time
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent


def medir(comando: list[str], entrada: bytes, vezes: int) -> str:
    tempos = []
    for _ in range(vezes):
        inicio = time.perf_counter()
        subprocess.run(comando, input=entrada, capture_output=True, check=True)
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
    casos = json.loads((REPO / "corpus" / "casos.json").read_text(encoding="utf-8"))
    casos = casos["casos"] if isinstance(casos, dict) else casos
    caso = next(c for c in casos if c["tipo"] == "politica")
    config = json.loads((REPO / "config" / "roteador.config.json").read_text(encoding="utf-8"))
    entrada = json.dumps({"config": config, "respostas": caso["respostas"], "texto": caso["texto"]}).encode()
    motores = [("rust", [a.binario])]
    if a.python:
        motores.append(("python", [sys.executable, "-I", str(REPO / "python" / "entrada.py")]))
    for nome, base in motores:
        print(f"{nome:6} politica     {medir(base + ['politica'], entrada, a.vezes)}")
        print(f"{nome:6} status-linha {medir(base + ['status-linha'], b'{}', a.vezes)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
