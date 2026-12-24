"""Confere a regra de dependência entre camadas do pacote `roteador_motor` (plano 49, 4.1).

- `nucleo/`: só biblioteca padrão sem E/S e o próprio núcleo. Proibido importar
  `portas`, `adaptadores`, `extensoes`, os módulos da aplicação (`hooks/`) e
  módulos de E/S (`os`, `pathlib`, `subprocess`, `socket`, `urllib`, ...); e
  proibido chamar relógio (`datetime.now`, `time.time`...).
- `portas/`: `nucleo` e biblioteca padrão.
- `adaptadores/`: `nucleo`, `portas` e biblioteca padrão.
- `extensoes/`: `nucleo`, `portas`, a própria camada e, como exceção declarada, o
  módulo `execucao` da aplicação (a extensão é a casca dele na transição).

    python3 ferramentas/checar_camadas.py      # sai com 1 e lista as violações
"""

from __future__ import annotations

import ast
import sys
from pathlib import Path

PACOTE = Path(__file__).resolve().parent.parent / "python" / "roteador_motor"
APLICACAO = {"roteador", "continuidade", "execucao", "tarefas", "armazem", "caminhos", "avaliar_roteador",
             "gerar_stubs_skills", "validar_skills", "entrada", "instalar"}
ES_PROIBIDA_NO_NUCLEO = {"os", "pathlib", "subprocess", "socket", "urllib", "http", "shutil", "tempfile",
                         "io", "sys", "fcntl", "msvcrt", "time", "random", "uuid", "threading", "multiprocessing"}
RELOGIO = {("datetime", "now"), ("datetime", "utcnow"), ("datetime", "today"), ("date", "today"),
           ("time", "time"), ("time", "monotonic"), ("time", "perf_counter")}
PERMITIDAS = {
    "nucleo": {"nucleo"},
    "portas": {"nucleo", "portas"},
    "adaptadores": {"nucleo", "portas", "adaptadores"},
    "extensoes": {"nucleo", "portas", "extensoes"},
}
EXCECOES = {("extensoes", "execucao")}


def _camada_do_import(modulo: str, camada_atual: str) -> tuple[str | None, str]:
    """(camada interna importada ou None, raiz do módulo externo)."""
    partes = modulo.split(".")
    if partes[0] == "roteador_motor":
        return (partes[1] if len(partes) > 1 else "raiz"), ""
    return None, partes[0]


def verificar(pacote: Path = PACOTE) -> list[str]:
    violacoes = []
    for arquivo in sorted(pacote.rglob("*.py")):
        relativo = arquivo.relative_to(pacote)
        camada = relativo.parts[0] if len(relativo.parts) > 1 else "raiz"
        if camada not in PERMITIDAS:
            continue
        arvore = ast.parse(arquivo.read_text(encoding="utf-8"), filename=str(arquivo))
        for no in ast.walk(arvore):
            modulos: list[str] = []
            if isinstance(no, ast.Import):
                modulos = [a.name for a in no.names]
            elif isinstance(no, ast.ImportFrom):
                if no.level:  # relativo: `.x` fica na camada; `..x` sobe para outra
                    base = camada if no.level == 1 else None
                    alvo = (no.module or "").split(".")[0]
                    interna = base if base else alvo
                    if interna and interna not in PERMITIDAS[camada] and interna != camada:
                        violacoes.append(f"{relativo}:{no.lineno}: importa a camada `{interna}`")
                    continue
                modulos = [no.module or ""]
            for modulo in modulos:
                interna, externa = _camada_do_import(modulo, camada)
                if interna is not None and interna != "raiz" and interna not in PERMITIDAS[camada]:
                    violacoes.append(f"{relativo}:{no.lineno}: importa a camada `{interna}`")
                if externa in APLICACAO and (camada, externa) not in EXCECOES:
                    violacoes.append(f"{relativo}:{no.lineno}: importa o módulo da aplicação `{externa}`")
                if camada == "nucleo" and externa in ES_PROIBIDA_NO_NUCLEO:
                    violacoes.append(f"{relativo}:{no.lineno}: núcleo importa `{externa}` (E/S)")
            if camada == "nucleo" and isinstance(no, ast.Attribute) and isinstance(no.value, ast.Name):
                if (no.value.id, no.attr) in RELOGIO:
                    violacoes.append(f"{relativo}:{no.lineno}: núcleo lê o relógio (`{no.value.id}.{no.attr}`)")
    return violacoes


def main() -> int:
    violacoes = verificar()
    for v in violacoes:
        print(v)
    print(f"camadas: {'OK' if not violacoes else f'{len(violacoes)} violação(ões)'}")
    return 1 if violacoes else 0


if __name__ == "__main__":
    sys.exit(main())
