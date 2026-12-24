"""Troca dos ganchos do VPS para o plugin (plano 49, 4.7 e M5.5). Reversível.

    trocar-ganchos-vps.sh [--seco]            mostra o que mudaria (padrão; não grava nada)
    trocar-ganchos-vps.sh --aplicar           faz a troca, com backup e kill switch
    trocar-ganchos-vps.sh --reverter [PASTA]  restaura o backup (o último, sem PASTA)
    trocar-ganchos-vps.sh --status            ganchos registrados, kill switch e backups

O que a troca faz, nesta ordem:

1. Confere o plugin (manifesto, marketplace, `hooks/hooks.json`, `python/entrada.py versao`)
   e recusa se houver sessão sendo retomada pela continuidade (`--forcar` ignora).
2. Liga o kill switch (`<CLAUDE_CONFIG_DIR>/roteador-desligado`): o motor novo fica
   mudo enquanto os arquivos mudam.
3. Backup (modo 600) do settings global, do settings do projeto e da unit do timer,
   com `manifesto.json` (caminho e sha256 de cada um).
4. Settings global: tira os ganchos manuais do roteador e da continuidade (os que
   chamam `.claude/hooks/roteador.py` ou `.claude/hooks/continuidade.py`). Os demais
   ganchos e chaves ficam como estão. Tirar ANTES de habilitar o plugin (plano, riscos).
5. Settings do projeto: tira os mesmos ganchos manuais, troca o `statusLine` por
   `entrada.py status-linha` e habilita o plugin (`extraKnownMarketplaces` com a pasta
   do plugin como marketplace local + `enabledPlugins`).
6. Unit do timer: `ExecStart` passa a `entrada.py verificar`, com `CLAUDE_PROJECT_DIR`
   do projeto e `KillMode=process` (D11); `systemctl daemon-reload` (`--sem-recarregar`
   pula).
7. Desliga o kill switch e imprime o checklist de validação (`docs/migracao-vps.md`).

Qualquer erro entre 3 e 6 restaura o backup na hora. Só biblioteca padrão.
"""

from __future__ import annotations

import argparse
import difflib
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
PROJETO_PADRAO = Path("/opt/smartcore/ops/smart-core-assistant-v2/smart-agent-config")
UNIT_PADRAO = Path("/etc/systemd/system/roteador-continuidade.service")
MARKETPLACE = "roteador-claude"
PLUGIN = "roteador"
ARQ_DESLIGADO = "roteador-desligado"
# Gancho manual do roteador ou da continuidade (caminho do script em `command` ou `args`).
RE_LEGADO = re.compile(r"[\\/]\.claude[\\/]hooks[\\/](roteador|continuidade)\.py\b")


class ErroTroca(Exception):
    pass


# ------------------------------------------------------------------ caminhos
def config_claude() -> Path:
    base = (os.environ.get("CLAUDE_CONFIG_DIR") or "").strip()
    return Path(base).expanduser() if base else Path.home() / ".claude"


def kill_switch() -> Path:
    return config_claude() / ARQ_DESLIGADO


# ------------------------------------------------------------------ JSON
def ler_json(caminho: Path) -> dict:
    if not caminho.exists():
        return {}
    dados = json.loads(caminho.read_text(encoding="utf-8"))
    if not isinstance(dados, dict):
        raise ErroTroca(f"{caminho}: não é um objeto JSON")
    return dados


def texto_json(dados: dict) -> str:
    return json.dumps(dados, ensure_ascii=False, indent=2) + "\n"


def gravar_atomico(caminho: Path, texto: str, modo: int | None = None) -> None:
    caminho.parent.mkdir(parents=True, exist_ok=True)
    tmp = caminho.with_name(f".{caminho.name}.{os.getpid()}.tmp")
    tmp.write_text(texto, encoding="utf-8")
    if modo is not None:
        os.chmod(tmp, modo)
    elif caminho.exists():
        os.chmod(tmp, caminho.stat().st_mode & 0o777)
    os.replace(tmp, caminho)


def sha256(caminho: Path) -> str | None:
    return hashlib.sha256(caminho.read_bytes()).hexdigest() if caminho.exists() else None


# ------------------------------------------------------------------ ganchos
def legado(handler: dict) -> bool:
    partes = [str(handler.get("command") or "")] + [str(a) for a in handler.get("args") or []]
    return any(RE_LEGADO.search(p) for p in partes)


def tirar_legados(settings: dict) -> tuple[dict, int]:
    """Cópia sem os handlers manuais do roteador/continuidade; grupos e eventos vazios saem."""
    novo = json.loads(json.dumps(settings))
    ganchos = novo.get("hooks")
    if not isinstance(ganchos, dict):
        return novo, 0
    removidos = 0
    for evento in list(ganchos):
        grupos = []
        for grupo in ganchos[evento] or []:
            handlers = grupo.get("hooks") or []
            ficam = [h for h in handlers if not legado(h)]
            removidos += len(handlers) - len(ficam)
            if ficam:
                grupos.append({**grupo, "hooks": ficam})
        if grupos:
            ganchos[evento] = grupos
        else:
            del ganchos[evento]
    if not ganchos:
        del novo["hooks"]
    return novo, removidos


def comando_status_linha(plugin: Path) -> str:
    return f'python3 -I "{plugin / "python" / "entrada.py"}" status-linha'


def settings_projeto_novo(settings: dict, plugin: Path) -> tuple[dict, int]:
    novo, removidos = tirar_legados(settings)
    novo["statusLine"] = {"type": "command", "command": comando_status_linha(plugin), "padding": 0}
    novo.setdefault("extraKnownMarketplaces", {})[MARKETPLACE] = {
        "source": {"source": "directory", "path": str(plugin)}
    }
    novo.setdefault("enabledPlugins", {})[f"{PLUGIN}@{MARKETPLACE}"] = True
    return novo, removidos


def unit_nova(texto: str, plugin: Path, projeto: Path) -> str:
    """Troca o `ExecStart` e garante `CLAUDE_PROJECT_DIR` e `KillMode=process`; o resto fica."""
    exec_novo = f"ExecStart=/usr/bin/python3 -I {plugin / 'python' / 'entrada.py'} verificar"
    linhas = [ln for ln in texto.splitlines()
              if not ln.startswith(("Environment=CLAUDE_PROJECT_DIR=", 'Environment="CLAUDE_PROJECT_DIR=',
                                    "KillMode="))]
    saida, trocou = [], False
    for ln in linhas:
        if ln.startswith("ExecStart="):
            saida += [f"Environment=CLAUDE_PROJECT_DIR={projeto}", exec_novo, "KillMode=process"]
            trocou = True
        else:
            saida.append(ln)
    if not trocou:
        raise ErroTroca("a unit não tem ExecStart")
    return "\n".join(saida) + "\n"


# ------------------------------------------------------------------ plano
def planejar(a) -> list[tuple[Path, str | None, str, str]]:
    """(arquivo, texto atual ou None, texto novo, resumo) de cada arquivo que muda."""
    mudancas = []
    atual_g = a.settings_global.read_text(encoding="utf-8") if a.settings_global.exists() else None
    novo_g, rem_g = tirar_legados(ler_json(a.settings_global))
    mudancas.append((a.settings_global, atual_g, texto_json(novo_g), f"{rem_g} gancho(s) manual(is) removido(s)"))
    atual_p = a.settings_projeto.read_text(encoding="utf-8") if a.settings_projeto.exists() else None
    novo_p, rem_p = settings_projeto_novo(ler_json(a.settings_projeto), a.plugin)
    mudancas.append((a.settings_projeto, atual_p, texto_json(novo_p),
                     f"{rem_p} gancho(s) manual(is) removido(s); plugin habilitado; statusLine novo"))
    if not a.sem_timer:
        if not a.unit.exists():
            raise ErroTroca(f"unit não encontrada: {a.unit} (use --sem-timer)")
        atual_u = a.unit.read_text(encoding="utf-8")
        mudancas.append((a.unit, atual_u, unit_nova(atual_u, a.plugin, a.projeto), "verificar pelo ponto de entrada"))
    return [m for m in mudancas if m[1] != m[2]]


def conferir_plugin(plugin: Path) -> str:
    for rel in (".claude-plugin/plugin.json", ".claude-plugin/marketplace.json", "hooks/hooks.json",
                "python/entrada.py"):
        if not (plugin / rel).is_file():
            raise ErroTroca(f"plugin incompleto: falta {rel} em {plugin}")
    marketplace = ler_json(plugin / ".claude-plugin" / "marketplace.json")
    if marketplace.get("name") != MARKETPLACE or not any(p.get("name") == PLUGIN for p in marketplace.get("plugins", [])):
        raise ErroTroca(f"marketplace.json não declara {PLUGIN}@{MARKETPLACE}")
    feito = subprocess.run([sys.executable, "-I", str(plugin / "python" / "entrada.py"), "versao"],
                           capture_output=True, text=True, timeout=30, check=False)
    if feito.returncode != 0:
        raise ErroTroca(f"entrada.py versao falhou: {feito.stderr.strip()[:300]}")
    return feito.stdout.strip()


def retomadas_em_curso() -> list[str]:
    base = (os.environ.get("ROTEADOR_CONTINUIDADE_DIR") or "").strip()
    pasta = Path(base).expanduser() if base else config_claude() / "roteador-continuidade"
    try:
        estado = json.loads((pasta / "estado.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return []
    return [sid for sid, s in (estado.get("sessoes") or {}).items()
            if isinstance(s, dict) and s.get("situacao") == "retomando"]


# ------------------------------------------------------------------ ações
def _mascarar(texto: str) -> str:
    sys.path.insert(0, str(REPO / "python"))
    try:
        from roteador_motor.nucleo.mascarar import mascarar
    except ImportError:
        return texto
    return mascarar(texto)


def _para_exibir(texto: str | None) -> str:
    """Texto do diff sem segredo: valores de `env` ocultos (JSON) e máscara em tudo."""
    if not texto:
        return ""
    try:
        dados = json.loads(texto)
    except ValueError:
        dados = None
    if isinstance(dados, dict):
        if isinstance(dados.get("env"), dict):
            dados["env"] = {k: "<oculto>" for k in dados["env"]}
        texto = texto_json(dados)
    else:
        texto = re.sub(r"^(Environment=\"?[A-Za-z0-9_]*(?:KEY|TOKEN|SECRET|SENHA|PASSWORD|PASS)[A-Za-z0-9_]*=).*$",
                       r"\1<oculto>", texto, flags=re.M | re.I)
    return _mascarar(texto)


def mostrar_diffs(mudancas) -> None:
    if not mudancas:
        print("nada a mudar: a troca já foi aplicada")
        return
    for arquivo, atual, novo, resumo in mudancas:
        print(f"== {arquivo} ({resumo})")
        sys.stdout.writelines(difflib.unified_diff(
            _para_exibir(atual).splitlines(True), _para_exibir(novo).splitlines(True),
            f"{arquivo} (atual)", f"{arquivo} (novo)"))
        print()


def fazer_backup(a, arquivos: list[Path]) -> Path:
    momento = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    pasta = a.backups / momento
    pasta.mkdir(parents=True, mode=0o700)
    manifesto = {"criado_em": momento, "arquivos": []}
    for i, arquivo in enumerate(arquivos):
        item = {"original": str(arquivo), "existia": arquivo.exists(), "sha256": sha256(arquivo)}
        if arquivo.exists():
            copia = pasta / f"{i:02d}-{arquivo.name}"
            shutil.copy2(arquivo, copia)
            os.chmod(copia, 0o600)
            item["copia"] = copia.name
            item["modo"] = oct(arquivo.stat().st_mode & 0o777)
        manifesto["arquivos"].append(item)
    gravar_atomico(pasta / "manifesto.json", texto_json(manifesto), 0o600)
    return pasta


def restaurar(pasta: Path) -> list[str]:
    manifesto = ler_json(pasta / "manifesto.json")
    if not manifesto.get("arquivos"):
        raise ErroTroca(f"{pasta}: sem manifesto.json")
    feitos = []
    for item in manifesto["arquivos"]:
        original = Path(item["original"])
        if item.get("existia"):
            copia = pasta / item["copia"]
            if sha256(copia) != item["sha256"]:
                raise ErroTroca(f"cópia corrompida: {copia}")
            tmp = original.with_name(f".{original.name}.{os.getpid()}.tmp")
            shutil.copy2(copia, tmp)
            os.chmod(tmp, int(item.get("modo") or "0o600", 8))
            os.replace(tmp, original)
        elif original.exists():
            original.unlink()
        feitos.append(str(original))
    return feitos


def ultimo_backup(backups: Path) -> Path | None:
    pastas = sorted(p for p in backups.glob("*") if (p / "manifesto.json").exists()) if backups.exists() else []
    return pastas[-1] if pastas else None


def recarregar(a) -> None:
    if a.sem_timer or a.sem_recarregar:
        return
    subprocess.run(["systemctl", "daemon-reload"], check=True, timeout=60)


def aplicar(a) -> int:
    versao = conferir_plugin(a.plugin)
    print(f"plugin: {versao}")
    rodando = retomadas_em_curso()
    if rodando and not a.forcar:
        raise ErroTroca(f"sessão sendo retomada agora ({', '.join(rodando)}); espere terminar ou use --forcar")
    mudancas = planejar(a)
    if not mudancas:
        print("nada a mudar: a troca já foi aplicada")
        return 0
    chave = kill_switch()
    ja_desligado = chave.exists()
    chave.parent.mkdir(parents=True, exist_ok=True)
    chave.touch()
    backup = fazer_backup(a, [m[0] for m in mudancas])
    print(f"backup: {backup}")
    try:
        for arquivo, _atual, novo, resumo in mudancas:
            gravar_atomico(arquivo, novo)
            print(f"gravado: {arquivo} ({resumo})")
        recarregar(a)
    except Exception as erro:
        restaurar(backup)
        try:
            recarregar(a)
        except Exception:  # noqa: BLE001 - o erro original é o que importa
            pass
        raise ErroTroca(f"troca desfeita (backup restaurado): {erro}") from erro
    finally:
        if not ja_desligado:
            chave.unlink(missing_ok=True)
    print("\ntroca aplicada. Valide agora (docs/migracao-vps.md):")
    print("  1. sessão nova no projeto; /hooks mostra só os ganchos do plugin (nenhum manual)")
    print("  2. linha de status por sessão; `decisoes.jsonl` com gancho_ms e versao_motor")
    print(f"  3. reverter em 1 minuto: {Path(__file__).with_name('trocar-ganchos-vps.sh')} --reverter {backup}")
    print(f"  kill switch imediato: touch {chave}")
    return 0


def reverter(a) -> int:
    pasta = a.pasta or ultimo_backup(a.backups)
    if pasta is None:
        raise ErroTroca(f"nenhum backup em {a.backups}")
    for arquivo in restaurar(Path(pasta)):
        print(f"restaurado: {arquivo}")
    recarregar(a)
    kill_switch().unlink(missing_ok=True)
    print("ganchos antigos de volta; abra uma sessão nova para conferir")
    return 0


def status(a) -> int:
    for nome, caminho in (("global", a.settings_global), ("projeto", a.settings_projeto)):
        dados = ler_json(caminho)
        manuais = sum(1 for grupos in (dados.get("hooks") or {}).values() for g in grupos or []
                      for h in g.get("hooks") or [] if legado(h))
        plugin = bool((dados.get("enabledPlugins") or {}).get(f"{PLUGIN}@{MARKETPLACE}"))
        print(f"{nome:8} {caminho}: {manuais} gancho(s) manual(is); plugin {'habilitado' if plugin else 'não habilitado'}")
    if not a.sem_timer and a.unit.exists():
        exec_ = next((ln for ln in a.unit.read_text(encoding="utf-8").splitlines() if ln.startswith("ExecStart=")), "?")
        print(f"timer    {a.unit}: {exec_}")
    print(f"kill switch: {'LIGADO' if kill_switch().exists() else 'desligado'} ({kill_switch()})")
    ultimo = ultimo_backup(a.backups)
    print(f"último backup: {ultimo or 'nenhum'}")
    return 0


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(prog="trocar-ganchos-vps.sh", description=__doc__.split("\n\n")[0])
    modo = p.add_mutually_exclusive_group()
    modo.add_argument("--seco", action="store_true", help="mostra o que mudaria (padrão)")
    modo.add_argument("--aplicar", action="store_true")
    modo.add_argument("--reverter", nargs="?", const="", metavar="PASTA")
    modo.add_argument("--status", action="store_true")
    p.add_argument("--settings-global", type=Path, default=None)
    p.add_argument("--settings-projeto", type=Path, default=None)
    p.add_argument("--projeto", type=Path, default=PROJETO_PADRAO)
    p.add_argument("--plugin", type=Path, default=REPO)
    p.add_argument("--unit", type=Path, default=UNIT_PADRAO)
    p.add_argument("--backups", type=Path, default=None)
    p.add_argument("--sem-timer", action="store_true", help="não mexe na unit do timer")
    p.add_argument("--sem-recarregar", action="store_true", help="não roda systemctl daemon-reload")
    p.add_argument("--forcar", action="store_true", help="troca mesmo com retomada em curso")
    a = p.parse_args(argv)
    a.plugin = a.plugin.resolve()
    a.settings_global = a.settings_global or config_claude() / "settings.json"
    a.settings_projeto = a.settings_projeto or a.projeto / ".claude" / "settings.json"
    a.backups = a.backups or config_claude() / "roteador-troca-backups"
    a.pasta = Path(a.reverter) if a.reverter else None
    try:
        if a.aplicar:
            return aplicar(a)
        if a.reverter is not None:
            return reverter(a)
        if a.status:
            return status(a)
        print("modo seco: nada é gravado (use --aplicar para trocar)\n")
        mostrar_diffs(planejar(a))
        return 0
    except ErroTroca as erro:
        print(f"erro: {erro}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
