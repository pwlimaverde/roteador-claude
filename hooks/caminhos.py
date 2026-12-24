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

Cada função lê o ambiente na hora: um teste pode trocar a variável e importar o
módulo de novo, sem estado escondido. Só biblioteca padrão.
"""

from __future__ import annotations

import os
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
