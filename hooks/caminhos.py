"""Caminhos do roteador, configuráveis por variável de ambiente.

Sem variável, vale o layout do monorepo de origem (os ganchos em
`<projeto>/.claude/hooks/`), para nada mudar onde ele já roda:

| Variável | Padrão | O que é |
|---|---|---|
| `ROTEADOR_HOME` | pai da pasta destes scripts (`.claude/`) | base da configuração e do estado |
| `ROTEADOR_CONFIG` | `HOME/roteador.config.json`, senão `HOME/config/roteador.config.json` | configuração do roteador |
| `ROTEADOR_ESTADO` | `HOME/roteador` | estado do projeto (modo, decisões, sessões, execuções) |
| `ROTEADOR_RAIZ` | pai do `HOME` | raiz do projeto (onde fica `.context/` e `.claude/`) |
| `ROTEADOR_CATALOGO` | `RAIZ/.context` | biblioteca de skills (`skills/`) e agentes (`agents/`) |
| `ROTEADOR_RAIZ_REPOSITORIO` | pai da `RAIZ` | só sessões abertas dentro dela recebem as execuções ponta a ponta |
| `ROTEADOR_COMANDOS` | `RAIZ/.claude/commands` | destino dos stubs de comandos das skills |
| `ROTEADOR_CONTINUIDADE_DIR` | `CLAUDE_CONFIG_DIR/roteador-continuidade` (ou `~/.claude/...`) | estado da continuidade, por usuário |
| `ROTEADOR_PYTHON` | `../python` ou `./python` a partir destes scripts | pasta do pacote `roteador_motor` |

A configuração v2 do plugin (`ESTADO/config.json`) vence os caminhos antigos
quando existe.

Cada função lê o ambiente na hora: um teste pode trocar a variável e importar o
módulo de novo, sem estado escondido. Só biblioteca padrão.
"""

from __future__ import annotations

import os
import sys
from pathlib import Path

DIR_SCRIPTS = Path(__file__).resolve().parent


def _env(nome: str) -> Path | None:
    valor = (os.environ.get(nome) or "").strip()
    return Path(valor).expanduser() if valor else None


def home() -> Path:
    return _env("ROTEADOR_HOME") or DIR_SCRIPTS.parent


def config() -> Path:
    explicito = _env("ROTEADOR_CONFIG")
    if explicito:
        return explicito
    v2 = estado() / "config.json"
    if v2.exists():
        return v2  # layout do plugin (plano 49, 4.2): `.claude/roteador/config.json`
    base = home()
    direto = base / "roteador.config.json"
    if direto.exists():
        return direto
    # Layout deste repositório: a configuração fica em `config/`.
    alternativo = base / "config" / "roteador.config.json"
    return alternativo if alternativo.exists() else direto


def estado() -> Path:
    return _env("ROTEADOR_ESTADO") or home() / "roteador"


def raiz() -> Path:
    return _env("ROTEADOR_RAIZ") or home().parent


def catalogo() -> Path:
    return _env("ROTEADOR_CATALOGO") or raiz() / ".context"


def raiz_repositorio() -> Path:
    return _env("ROTEADOR_RAIZ_REPOSITORIO") or raiz().parent


def comandos() -> Path:
    return _env("ROTEADOR_COMANDOS") or raiz() / ".claude" / "commands"


def claude_usuario() -> Path:
    return _env("CLAUDE_CONFIG_DIR") or Path.home() / ".claude"


def continuidade() -> Path:
    return _env("ROTEADOR_CONTINUIDADE_DIR") or claude_usuario() / "roteador-continuidade"


def pacote() -> Path:
    """Pasta que contém o pacote `roteador_motor` (`ROTEADOR_PYTHON` ou ao lado dos scripts)."""
    explicito = _env("ROTEADOR_PYTHON")
    if explicito:
        return explicito
    for candidato in (DIR_SCRIPTS.parent / "python", DIR_SCRIPTS / "python"):
        if (candidato / "roteador_motor").is_dir():
            return candidato
    return DIR_SCRIPTS.parent / "python"


def garantir_pacote() -> None:
    """Põe a pasta do pacote no `sys.path` (uma vez)."""
    pasta = str(pacote())
    if pasta not in sys.path:
        sys.path.insert(0, pasta)


garantir_pacote()
