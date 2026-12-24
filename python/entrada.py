"""Ponto de entrada único do roteador (plano 49, 4.2 e N9).

    python3 entrada.py hook                  < JSON do evento   (gancho; despacha por hook_event_name)
    python3 entrada.py tarefa [listar [--todas] | mostrar <id> | fechar <id> [--abandonar]]
    python3 entrada.py modo [on|skills|off|status]
    python3 entrada.py status-linha          < JSON do statusLine
    python3 entrada.py verificar [--seco] [--sessao <sid>]
    python3 entrada.py execucao <args do execucao.py>
    python3 entrada.py instalar --projeto <dir> [--agendador systemd|cron|schtasks] [...]
    python3 entrada.py config migrar
    python3 entrada.py politica              < {"config", "respostas", "texto", "anterior", ...}
    python3 entrada.py mascarar              < texto        (segredos trocados por marcadores)
    python3 entrada.py versao

É a raiz de composição: liga o pacote `roteador_motor` (núcleo, portas,
adaptadores, extensões) à aplicação em transição (`hooks/`). Antes de importar
os módulos, resolve os caminhos do projeto a partir de `CLAUDE_PROJECT_DIR`
(gancho) ou da pasta atual (linha de comando), sem sobrepor variável já
definida, e marca a versão do plugin.

Contrato de saída do gancho: código 0 sempre, exceto `FileChanged` com
despertar (2, contrato do `asyncRewake`). Um `UserPromptSubmit` roda o roteador
e a continuidade no mesmo processo e junta os dois contextos.
"""

from __future__ import annotations

import json
import os
import sys
import time
from pathlib import Path

_INICIO = time.perf_counter()

DIR_PYTHON = Path(__file__).resolve().parent
RAIZ_PLUGIN = DIR_PYTHON.parent
DIR_HOOKS = RAIZ_PLUGIN / "hooks"

# Eventos que só a continuidade trata (o roteador só olha o UserPromptSubmit).
EVENTOS_CONTINUIDADE = (
    "SessionStart", "Stop", "StopFailure", "Notification", "PreToolUse", "PostToolUse",
    "SubagentStop", "FileChanged", "CwdChanged",
)


def _raiz_git(pasta: Path) -> Path | None:
    for candidato in (pasta, *pasta.parents):
        if (candidato / ".git").exists():
            return candidato
    return None


def preparar_ambiente(ambiente: dict | None = None) -> dict:
    """Define os caminhos do projeto que ainda não estiverem no ambiente; devolve o que definiu."""
    env = os.environ if ambiente is None else ambiente
    projeto = Path(env.get("CLAUDE_PROJECT_DIR") or os.getcwd()).resolve()
    padroes = {
        "ROTEADOR_HOME": projeto / ".claude",
        "ROTEADOR_ESTADO": projeto / ".claude" / "roteador",
        "ROTEADOR_RAIZ": projeto,
        "ROTEADOR_RAIZ_REPOSITORIO": _raiz_git(projeto) or projeto,
        "ROTEADOR_PYTHON": DIR_PYTHON,
    }
    definidos = {}
    for nome, valor in padroes.items():
        if not (env.get(nome) or "").strip():
            env[nome] = str(valor)
            definidos[nome] = str(valor)
    # Projeto sem `instalar`: vale o modelo do plugin (v2, extensões do projeto de origem
    # desligadas), para o roteador funcionar em vez de ficar mudo por falta de configuração.
    if not (env.get("ROTEADOR_CONFIG") or "").strip():
        home = Path(env["ROTEADOR_HOME"])
        candidatos = (Path(env["ROTEADOR_ESTADO"]) / "config.json", home / "roteador.config.json",
                      home / "config" / "roteador.config.json")
        if not any(c.exists() for c in candidatos):
            env["ROTEADOR_CONFIG"] = str(RAIZ_PLUGIN / "modelos" / "config.json")
            definidos["ROTEADOR_CONFIG"] = env["ROTEADOR_CONFIG"]
    if not env.get("ROTEADOR_VERSAO_PLUGIN"):
        try:
            manifesto = json.loads((RAIZ_PLUGIN / ".claude-plugin" / "plugin.json").read_text(encoding="utf-8"))
            env["ROTEADOR_VERSAO_PLUGIN"] = str(manifesto.get("version") or "")
        except (OSError, ValueError):
            pass
    return definidos


def _importar_caminhos() -> None:
    for pasta in (str(DIR_HOOKS), str(DIR_PYTHON)):
        if pasta not in sys.path:
            sys.path.insert(0, pasta)


def _juntar(*saidas: dict | None) -> dict | None:
    """Junta as saídas `hookSpecificOutput` (contexto concatenado, demais campos do último)."""
    final: dict = {}
    contextos = []
    for saida in saidas:
        especifico = (saida or {}).get("hookSpecificOutput") or {}
        if especifico.get("additionalContext"):
            contextos.append(especifico["additionalContext"])
        final.update({k: v for k, v in especifico.items() if k != "additionalContext"})
    if contextos:
        final["additionalContext"] = "\n\n".join(contextos)
    return {"hookSpecificOutput": final} if final.get("additionalContext") or len(final) > 1 else None


def tratar_evento(entrada: dict) -> tuple[int, dict | None, str | None]:
    """(código, saída JSON, texto do stderr) para um evento já lido. Nunca levanta."""
    evento = entrada.get("hook_event_name")
    try:
        if evento == "UserPromptSubmit":
            import continuidade
            import roteador

            saida_r = roteador.gancho(entrada, _INICIO)
            _, saida_c, _ = continuidade.gancho(entrada)
            return 0, _juntar(saida_r, saida_c), None
        if evento in EVENTOS_CONTINUIDADE:
            import continuidade

            codigo, saida, aviso = continuidade.gancho(entrada)
            # Só o FileChanged pode sair com 2 (despertar); qualquer outro 2 seria bloqueio.
            return (codigo if evento == "FileChanged" else 0), saida, aviso
    except Exception:  # noqa: BLE001 - o gancho nunca derruba a sessão
        pass
    return 0, None, None


def _ler_stdin() -> dict:
    try:
        if sys.stdin is None or sys.stdin.isatty():
            return {}
        bruto = sys.stdin.buffer.read().decode("utf-8", "replace")
        dados = json.loads(bruto) if bruto.strip() else {}
    except (OSError, ValueError):
        return {}
    return dados if isinstance(dados, dict) else {}


ARQ_DESLIGADO = "roteador-desligado"


def desligado() -> bool:
    """Kill switch: `ROTEADOR_DESLIGADO=1` ou o arquivo `<CLAUDE_CONFIG_DIR ou ~/.claude>/roteador-desligado`.

    Com ele, o gancho sai com 0 sem ler nem gravar nada e o verificador não retoma
    sessões. Serve para a troca dos ganchos no VPS e para desligar tudo em segundos.
    """
    if (os.environ.get("ROTEADOR_DESLIGADO") or "").strip().lower() in ("1", "true", "sim", "on"):
        return True
    base = (os.environ.get("CLAUDE_CONFIG_DIR") or "").strip()
    pasta = Path(base).expanduser() if base else Path.home() / ".claude"
    return (pasta / ARQ_DESLIGADO).exists()


def comando_hook() -> int:
    if desligado():
        return 0
    entrada = _ler_stdin()
    if not entrada.get("hook_event_name"):
        sys.stderr.write("uso: entrada.py hook < JSON do evento do Claude Code\n")
        return 0
    codigo, saida, aviso = tratar_evento(entrada)
    try:
        if aviso:
            sys.stderr.buffer.write(aviso.encode("utf-8"))
            sys.stderr.buffer.flush()
        if saida:
            sys.stdout.buffer.write(json.dumps(saida, ensure_ascii=False).encode("utf-8"))
            sys.stdout.buffer.flush()
    except Exception:  # noqa: BLE001
        pass
    return codigo


def comando_verificar(argv: list[str]) -> int:
    if desligado():
        sys.stderr.write("roteador: desligado (kill switch); nada verificado\n")
        return 0
    import continuidade

    if "--sessao" in argv:
        i = argv.index("--sessao")
        if i + 1 >= len(argv):
            sys.stderr.write("uso: entrada.py verificar --sessao <sid>\n")
            return 2
        return continuidade.retomar(argv[i + 1])
    return continuidade.verificar(seco="--seco" in argv)


def comando_config(argv: list[str]) -> int:
    import roteador
    from roteador_motor.nucleo import config as nucleo_config

    if argv[:1] != ["migrar"]:
        sys.stderr.write("uso: entrada.py config migrar\n")
        return 2
    arquivo = roteador.ARQ_CONFIG
    dados = json.loads(arquivo.read_text(encoding="utf-8"))
    if nucleo_config.versao(dados) >= nucleo_config.VERSAO_ATUAL:
        print(f"{arquivo}: já está na v{nucleo_config.VERSAO_ATUAL}")
        return 0
    roteador.migrar_config_no_arquivo(arquivo, dados)
    print(f"{arquivo}: migrada para a v{nucleo_config.VERSAO_ATUAL} (backup em {arquivo.name}.v1.bak)")
    return 0


def comando_politica() -> int:
    """Decisão pura (núcleo) a partir de um JSON no stdin: contrato da paridade Python × Rust."""
    from roteador_motor.nucleo import config as nucleo_config
    from roteador_motor.nucleo import politica

    dados = _ler_stdin()
    config = nucleo_config.normalizar(dados.get("config") or {})
    if dados.get("falha"):
        d = politica.decisao_de_falha(config, dados["falha"], dados.get("skill_forcada"), dados.get("fase_skill"))
    else:
        d = politica.decidir(
            config, dados.get("respostas") or {}, texto=dados.get("texto") or "", anterior=dados.get("anterior"),
            nivel_forcado=dados.get("nivel_forcado"), skill_forcada=dados.get("skill_forcada"),
            fase_skill=dados.get("fase_skill"),
        )
    print(json.dumps(d, ensure_ascii=False, sort_keys=True))
    return 0


USO = __doc__.split("\n\n")[1] if __doc__ else ""


def main(argv: list[str] | None = None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    comando = argv[0] if argv else ""
    if comando == "hook" and desligado():
        return 0
    # Gancho: nem a preparação nem o import podem derrubar a sessão.
    try:
        preparar_ambiente()
        _importar_caminhos()
    except Exception:  # noqa: BLE001
        if comando == "hook":
            return 0
        raise
    if comando == "hook":
        return comando_hook()
    if sys.stdout is not None and hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    if comando == "tarefa":
        import roteador

        return roteador.cli_tarefas(argv[1:])
    if comando == "modo":
        import roteador

        return roteador.cli(argv[1:] or ["status"])
    if comando == "status-linha":
        import roteador

        return roteador.cli(["status-linha"])
    if comando == "verificar":
        return comando_verificar(argv[1:])
    if comando == "execucao":
        import execucao

        return execucao.main(argv[1:])
    if comando == "instalar":
        import instalar

        return instalar.main(argv[1:])
    if comando == "config":
        return comando_config(argv[1:])
    if comando == "politica":
        return comando_politica()
    if comando == "mascarar":
        from roteador_motor.nucleo.mascarar import mascarar

        print(mascarar(sys.stdin.read() if sys.stdin is not None else ""), end="")
        return 0
    if comando == "versao":
        from roteador_motor import VERSAO_MOTOR

        print(f"motor {VERSAO_MOTOR} · plugin {os.environ.get('ROTEADOR_VERSAO_PLUGIN') or '?'}")
        return 0
    sys.stderr.write(USO + "\n")
    return 2


if __name__ == "__main__":
    sys.exit(main())
