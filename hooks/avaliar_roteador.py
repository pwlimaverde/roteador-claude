"""Calibração do roteador em modo seco (não injeta nada, não grava no log).

Lê `avaliar_casos.json` (mensagem, nível e skill esperados; `continuacao`
quando o caso depende da tarefa anterior), consulta o Jev como o gancho faz e
imprime a matriz de nível, o acerto de skill e as latências. Também mede a
partida do processo do gancho, para o critério de portar para Rust.

Uso: py -3 .claude/hooks/avaliar_roteador.py [--json saida.json]

Modo offline (sem Jev, sem rede; roda no CI):
`python3 avaliar_roteador.py --gravado corpus/exemplos.jsonl` reconstrói as respostas
gravadas no corpus de decisões, aplica a política v1 e a v2 e imprime a
distribuição de níveis e os casos `dificil` do Jev rebaixados (plano 49, item 2.2).
"""

from __future__ import annotations

import json
import statistics
import subprocess
import sys
import time
from collections import Counter
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import roteador as r  # noqa: E402

ARQ_CASOS = Path(__file__).resolve().parent / "avaliar_casos.json"

# Tarefa anterior sintética para os casos de continuação.
ANTERIOR = {
    "mensagem": "o worker está processando a mesma mensagem duas vezes, descobre por quê",
    "nivel_final": "dificil",
    "especialista": "Backend Specialist",
    "skill": "bug-investigation",
}


def p95(valores: list[int]) -> int:
    if not valores:
        return 0
    ordenados = sorted(valores)
    return ordenados[max(0, int(round(0.95 * len(ordenados))) - 1)]


def medir_partida(vezes: int = 5) -> list[int]:
    """Tempo do processo do gancho num atalho que sai antes da rede."""
    gancho = str(Path(r.__file__).resolve())
    tempos = []
    for _ in range(vezes):
        inicio = time.perf_counter()
        subprocess.run(
            ["py", "-3", gancho, "--cli", "status"],
            capture_output=True,
            check=False,
        )
        tempos.append(int((time.perf_counter() - inicio) * 1000))
    return tempos


def respostas_do_registro(d: dict) -> dict:
    """Respostas do Jev reconstruídas de uma linha do corpus de decisões."""
    resp: dict = {}
    if d.get("nivel_jev"):
        resp["nivel"] = {"choice": d["nivel_jev"], "confidence": d.get("nivel_confianca")}
    if d.get("risco") is not None:
        resp["risco"] = {"noul": d["risco"]}
    if d.get("continuacao") is not None:
        resp["continuacao"] = {"noul": d["continuacao"]}
    if d.get("skill_candidata"):
        probs = {d["skill_candidata"]: d.get("skill_chance") or 0.0}
        if d.get("skill_segunda"):
            probs[d["skill_segunda"]] = d.get("skill_segunda_chance") or 0.0
        resp["skill"] = {"choice": d["skill_candidata"], "confidence": d.get("skill_confianca"),
                         "probabilities": probs}
    if d.get("especialista_jev"):
        resp["especialista"] = {"choice": d["especialista_jev"], "confidence": d.get("especialista_confianca")}
    return resp


def distribuicao_gravada(caminho: Path, config: dict, versao: int) -> dict:
    """Aplica a política `versao` às decisões gravadas do modo `on` (sem atalho).

    A tarefa anterior de cada linha é a decisão anterior da mesma sessão (rótulo
    `sessao`), recalculada com a mesma política. Devolve contagem por nível, total,
    os casos em que o Jev disse `dificil` e o nível final ficou abaixo, e quantas
    linhas a v1 reconstruída reproduz do log (sanidade da reconstrução).
    """
    cfg = dict(config, politica={"versao": versao})
    niveis: Counter = Counter()
    rebaixados: list[dict] = []
    reproduz = total = 0
    ultima: dict[str, dict] = {}
    for linha in caminho.read_text(encoding="utf-8").splitlines():
        if not linha.strip():
            continue
        d = json.loads(linha)
        if d.get("modo") != "on" or d.get("atalho") or not d.get("nivel_jev"):
            continue
        anterior = ultima.get(d.get("sessao") or "")
        decisao = r.decidir(cfg, respostas_do_registro(d), texto="", anterior=anterior)
        ultima[d.get("sessao") or ""] = {
            "nivel_final": decisao["nivel_final"], "especialista": decisao["especialista"],
            "skill": decisao["skill"],
        }
        total += 1
        niveis[decisao["nivel_final"]] += 1
        reproduz += int(decisao["nivel_final"] == d.get("nivel_final"))
        if d["nivel_jev"] == "dificil" and decisao["nivel_final"] != "dificil":
            rebaixados.append({"sessao": d.get("sessao"), "nivel_final": decisao["nivel_final"]})
    return {"total": total, "niveis": dict(niveis), "rebaixados_dificil": rebaixados, "reproduz_log": reproduz}


def avaliar_gravado(caminho: Path) -> int:
    config = r.carregar_config()
    for versao in (1, 2):
        dist = distribuicao_gravada(caminho, config, versao)
        total = dist["total"] or 1
        partes = " · ".join(f"{n} {dist['niveis'].get(n, 0)} ({dist['niveis'].get(n, 0) / total:.0%})" for n in r._ORDEM)
        print(f"política v{versao}: {dist['total']} decisões · {partes} · dificil do Jev rebaixado: "
              f"{len(dist['rebaixados_dificil'])} · igual ao log: {dist['reproduz_log']}")
    return 0


def main() -> int:
    sys.stdout.reconfigure(encoding="utf-8")
    if len(sys.argv) > 2 and sys.argv[1] == "--gravado":
        return avaliar_gravado(Path(sys.argv[2]))
    config = r.carregar_config()
    cat = r.catalogo()
    casos = json.loads(ARQ_CASOS.read_text(encoding="utf-8"))
    elegiveis = {
        s: d
        for s, d in cat["skills"].items()
        if not s.startswith(tuple(config["skills_fora_do_jev_prefixos"]))
    }
    matriz: Counter = Counter()
    skill_ok = skill_fp = skill_fn = skill_troca = 0
    cont_ok = cont_total = 0
    latencias: list[int] = []
    linhas = []
    for caso in casos:
        anterior = ANTERIOR if "continuacao" in caso else None
        state = {"mensagem": r.mascarar(caso["mensagem"]), "projeto": config["projeto"]}
        if anterior:
            state["tarefa_anterior"] = {
                "mensagem": anterior["mensagem"],
                "nivel": anterior["nivel_final"],
                "especialista": anterior["especialista"],
                "skill": anterior["skill"],
            }
        perguntas = r.montar_perguntas(cat, elegiveis, anterior)
        try:
            respostas, ms = r.consultar_jev(config, state, perguntas)
        except r.FalhaJev as exc:
            print(f"FALHA ({exc.motivo}): {caso['mensagem']}")
            continue
        latencias.append(ms)
        d = r.decidir(config, respostas, texto=caso["mensagem"], anterior=anterior)

        esperado_nivel = caso["nivel"] or ANTERIOR["nivel_final"]
        esperado_skill = caso["skill"]
        if caso.get("continuacao") and esperado_skill is None:
            esperado_skill = ANTERIOR["skill"]
        matriz[(esperado_nivel, d["nivel_final"])] += 1

        obtida = d.get("skill")
        if obtida == esperado_skill:
            skill_ok += 1
        elif esperado_skill is None:
            skill_fp += 1
        elif obtida is None:
            skill_fn += 1
        else:
            skill_troca += 1
        if "continuacao" in caso:
            cont_total += 1
            if d["retomar"] == caso["continuacao"]:
                cont_ok += 1
        marca = "ok" if (obtida == esperado_skill and esperado_nivel == d["nivel_final"]) else "XX"
        linhas.append(
            f"{marca} nivel {esperado_nivel:>7}→{d['nivel_final']:<7}"
            f" (jev {d.get('nivel_jev')} {d.get('nivel_confianca') or 0:.2f}, risco "
            f"{d.get('risco') or 0:.2f}{', ↑' + d['escalada'] if d.get('escalada') else ''})"
            f" | skill {esperado_skill or '—'}→{obtida or '—'}"
            f" (cand {d.get('skill_candidata')} {d.get('skill_chance') or 0:.2f}/"
            f"{d.get('skill_confianca') or 0:.2f}) | {d['especialista']} | {caso['mensagem'][:60]}"
        )

    print("\n".join(linhas))
    total = sum(matriz.values())
    print("\nMatriz de nível (linha = esperado, coluna = decidido):")
    print(f"{'':>9}" + "".join(f"{n:>9}" for n in r._ORDEM))
    for e in r._ORDEM:
        print(f"{e:>9}" + "".join(f"{matriz[(e, o)]:>9}" for o in r._ORDEM))
    acerto_nivel = sum(matriz[(n, n)] for n in r._ORDEM)
    abaixo = sum(
        v for (e, o), v in matriz.items() if r._ORDEM.index(o) < r._ORDEM.index(e)
    )
    print(f"acerto de nível: {acerto_nivel}/{total} · decidido ABAIXO do esperado: {abaixo}")
    print(
        f"skill: acerto {skill_ok}/{total} · falso positivo {skill_fp} · "
        f"falso negativo {skill_fn} · trocada {skill_troca}"
    )
    print(f"continuação: {cont_ok}/{cont_total}")
    partida = medir_partida()
    jev_media = int(statistics.mean(latencias)) if latencias else 0
    print(
        f"latência do Jev: média {jev_media} ms · p95 {p95(latencias)} ms\n"
        f"partida do processo (py -3, sem rede): média {int(statistics.mean(partida))} ms · "
        f"p95 {p95(partida)} ms"
    )
    total_p95 = p95(partida) + p95(latencias)
    fracao = p95(partida) / total_p95 if total_p95 else 0
    portar = fracao > 0.30 or p95(partida) > 400
    print(
        f"partida/total no p95: {fracao:.0%} → "
        + ("PORTAR para Rust vale a pena" if portar else "manter em Python")
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
