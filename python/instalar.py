"""`roteador instalar`: prepara um projeto e, se pedido, o agendador da máquina (plano 49, 5.2).

    entrada.py instalar --projeto <dir> [--forcar]
                        [--agendador systemd|cron|schtasks [--usuario] [--destino-agendador <dir>]
                         [--intervalo-min 5] [--aplicar]]
    entrada.py instalar --remover-agendador systemd|cron|schtasks [--usuario] [--destino-agendador <dir>] [--aplicar]

No projeto, cria `.claude/roteador/` com `config.json` (esquema v2, a partir de
`modelos/config.json`), `regras.md` e um `.gitignore` que só deixa versionar
esses dois. Detecta o catálogo: com `.context/skills/`, `dotcontext` + `claude`;
sem ele, só `claude`. Nunca sobrescreve arquivo existente sem `--forcar`.

O agendador grava os arquivos (unit, crontab ou XML) com os caminhos já
resolvidos (4.8). Sem `--aplicar`, só grava e mostra os comandos de ativação;
com `--aplicar`, executa-os. Os passos do Claude Code (marketplace e `plugin
install`) são mostrados, não executados.
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
from pathlib import Path

DIR_PYTHON = Path(__file__).resolve().parent
RAIZ_PLUGIN = DIR_PYTHON.parent
DIR_MODELOS = RAIZ_PLUGIN / "modelos"
ENTRADA = DIR_PYTHON / "entrada.py"

GITIGNORE_ESTADO = (
    "# Estado de máquina do roteador: só a configuração e as regras vão para o git.\n"
    "*\n!.gitignore\n!config.json\n!regras.md\n"
)
PASSOS_PLUGIN = (
    "claude plugin marketplace add <repositório do roteador>",
    "claude plugin install roteador@roteador-claude --scope project",
)


def _gravar(caminho: Path, texto: str, forcar: bool, relatorio: list[str], codificacao: str = "utf-8") -> None:
    if caminho.exists() and not forcar:
        relatorio.append(f"mantido  {caminho}")
        return
    caminho.parent.mkdir(parents=True, exist_ok=True)
    caminho.write_text(texto, encoding=codificacao)
    relatorio.append(f"gravado  {caminho}")


def detectar_catalogo(projeto: Path) -> list[str]:
    return ["dotcontext", "claude"] if (projeto / ".context" / "skills").is_dir() else ["claude"]


def config_do_projeto(projeto: Path) -> dict:
    config = json.loads((DIR_MODELOS / "config.json").read_text(encoding="utf-8"))
    fontes = detectar_catalogo(projeto)
    config["catalogo"]["fontes"] = fontes
    if "dotcontext" in fontes and (projeto / ".context" / "workflow").is_dir():
        config["extensoes"]["prevc"]["ativa"] = True
    return config


def instalar_projeto(projeto: Path, forcar: bool = False) -> list[str]:
    relatorio: list[str] = []
    destino = projeto / ".claude" / "roteador"
    config = config_do_projeto(projeto)
    _gravar(destino / "config.json", json.dumps(config, ensure_ascii=False, indent=2) + "\n", forcar, relatorio)
    _gravar(destino / "regras.md", (DIR_MODELOS / "regras.md").read_text(encoding="utf-8"), forcar, relatorio)
    _gravar(destino / ".gitignore", GITIGNORE_ESTADO, forcar, relatorio)
    relatorio.append(f"catálogo: {', '.join(config['catalogo']['fontes'])}")
    return relatorio


def ambiente_do_agendador(projeto: Path | None) -> dict[str, str]:
    """Caminhos resolvidos agora, para o timer (que não roda dentro do Claude Code)."""
    sys.path.insert(0, str(RAIZ_PLUGIN / "hooks"))
    import caminhos

    ambiente = {"ROTEADOR_CONTINUIDADE_DIR": str(caminhos.continuidade()), "ROTEADOR_PYTHON": str(DIR_PYTHON)}
    if projeto is not None:
        ambiente["CLAUDE_PROJECT_DIR"] = str(projeto)
    return ambiente


def instalar_agendador(nome: str, *, projeto: Path | None, destino: Path | None, usuario: bool,
                       intervalo_min: int, aplicar: bool) -> tuple[list[str], int]:
    from roteador_motor.adaptadores.agendadores import agendador

    ag = agendador(nome, usuario=usuario)
    pasta = destino or ag.destino_padrao()
    executavel = [sys.executable, str(ENTRADA), "verificar"]
    relatorio: list[str] = []
    for arquivo, texto in ag.arquivos(executavel, ambiente_do_agendador(projeto), intervalo_min).items():
        _gravar(pasta / arquivo, texto, True, relatorio, "utf-16" if arquivo.endswith(".xml") else "utf-8")
    feito, codigo = _comandos(ag.comandos_ativar(pasta), aplicar)
    return relatorio + feito, codigo


def remover_agendador(nome: str, *, destino: Path | None, usuario: bool, aplicar: bool) -> tuple[list[str], int]:
    from roteador_motor.adaptadores.agendadores import agendador

    ag = agendador(nome, usuario=usuario)
    pasta = destino or ag.destino_padrao()
    relatorio, codigo = _comandos(ag.comandos_remover(pasta), aplicar)
    for arquivo in ag.arquivos([], {}, 5):
        caminho = pasta / arquivo
        if caminho.exists():
            caminho.unlink()
            relatorio.append(f"removido {caminho}")
    return relatorio, codigo


def _comandos(comandos: list[list[str]], aplicar: bool) -> tuple[list[str], int]:
    relatorio = []
    for cmd in comandos:
        if not aplicar:
            relatorio.append("para ativar: " + " ".join(cmd))
            continue
        feito = subprocess.run(cmd, capture_output=True, text=True, timeout=60, check=False)
        relatorio.append(f"executado ({feito.returncode}): " + " ".join(cmd))
        if feito.returncode != 0:
            return relatorio, feito.returncode
    return relatorio, 0


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(prog="roteador instalar", description=__doc__.split("\n\n")[0])
    p.add_argument("--projeto", type=Path)
    p.add_argument("--forcar", action="store_true", help="sobrescreve config.json, regras.md e .gitignore")
    p.add_argument("--agendador", choices=("systemd", "cron", "schtasks"))
    p.add_argument("--remover-agendador", choices=("systemd", "cron", "schtasks"))
    p.add_argument("--usuario", action="store_true", help="systemd: unit do usuário (systemctl --user)")
    p.add_argument("--destino-agendador", type=Path)
    p.add_argument("--intervalo-min", type=int, default=5)
    p.add_argument("--aplicar", action="store_true", help="executa os comandos de ativação/remoção")
    args = p.parse_args(argv)
    if not (args.projeto or args.agendador or args.remover_agendador):
        p.error("informe --projeto, --agendador ou --remover-agendador")
    if not 1 <= args.intervalo_min <= 59:
        p.error("--intervalo-min entre 1 e 59")
    projeto = args.projeto.resolve() if args.projeto else None
    linhas: list[str] = []
    codigo = 0
    if projeto is not None:
        if not projeto.is_dir():
            p.error(f"projeto não existe: {projeto}")
        linhas += instalar_projeto(projeto, args.forcar)
        linhas += ["no Claude Code (uma vez por projeto):"] + [f"  {c}" for c in PASSOS_PLUGIN]
    if args.agendador:
        feito, codigo = instalar_agendador(args.agendador, projeto=projeto, destino=args.destino_agendador,
                                           usuario=args.usuario, intervalo_min=args.intervalo_min,
                                           aplicar=args.aplicar)
        linhas += feito
    if args.remover_agendador:
        feito, codigo = remover_agendador(args.remover_agendador, destino=args.destino_agendador,
                                          usuario=args.usuario, aplicar=args.aplicar)
        linhas += feito
    print("\n".join(linhas))
    return codigo


if __name__ == "__main__":
    sys.path.insert(0, str(DIR_PYTHON))
    sys.exit(main())
