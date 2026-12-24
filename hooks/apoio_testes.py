"""Ambiente isolado para os testes (importe ANTES dos módulos do roteador).

Aponta todos os caminhos configuráveis (`caminhos.py`) e o estado da
continuidade para um diretório temporário do processo, e o catálogo para a
biblioteca sintética de `corpus/catalogo/`. Assim nenhum teste lê ou grava o
estado real da máquina (`~/.claude`, `.claude/roteador/`) nem depende do
layout do monorepo de origem. A configuração é a do repositório.
"""

from __future__ import annotations

import atexit
import os
import shutil
import tempfile
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
TMP = Path(tempfile.mkdtemp(prefix="roteador-testes-"))
atexit.register(shutil.rmtree, TMP, True)

# Projeto falso: `<repo>/smart-agent-config` imita o layout do monorepo, onde as
# sessões recebem a lista de execuções ponta a ponta.
RAIZ_REPOSITORIO = TMP / "repo"
PROJETO = RAIZ_REPOSITORIO / "smart-agent-config"
PROJETO.mkdir(parents=True)

os.environ.update(
    {
        "ROTEADOR_CONFIG": str(REPO / "config" / "roteador.config.json"),
        "ROTEADOR_ESTADO": str(TMP / "estado"),
        "ROTEADOR_RAIZ": str(PROJETO),
        "ROTEADOR_CATALOGO": str(REPO / "corpus" / "catalogo"),
        "ROTEADOR_RAIZ_REPOSITORIO": str(RAIZ_REPOSITORIO),
        "ROTEADOR_COMANDOS": str(TMP / "comandos"),
        "ROTEADOR_EXECUCAO_DIR": str(TMP / "estado" / "execucao"),
        "ROTEADOR_CONTINUIDADE_DIR": str(TMP / "continuidade"),
        "CLAUDE_CONFIG_DIR": str(TMP / "claude"),
        "ROTEADOR_MACHINE": "TESTE",
        # Nenhum teste pode achar o `claude` real (um trabalhador destacado da
        # continuidade rodaria `claude -p --resume`): caminho inexistente = falha ao iniciar.
        "ROTEADOR_CONTINUIDADE_CLAUDE": str(TMP / "claude-inexistente"),
    }
)
# Fora de qualquer unit systemd (o modo de lançamento do verificador depende disso).
os.environ.pop("INVOCATION_ID", None)
# Nada de chave real nem de sessão de origem herdada do ambiente de quem roda.
for _var in ("TYPESAFE_API_KEY", "ROTEADOR_CONTINUIDADE_ORIGEM"):
    os.environ.pop(_var, None)
