"""Troca dos ganchos do VPS para o plugin (plano 49, 4.7 e M5.5). Reversível.

    trocar-ganchos-vps.sh [--seco]            mostra o que mudaria (padrão; não grava nada)
    trocar-ganchos-vps.sh --aplicar           faz a troca, com backup e kill switch
    trocar-ganchos-vps.sh --reverter [PASTA]  restaura o backup (o último, sem PASTA)
    trocar-ganchos-vps.sh --status            ganchos registrados, kill switch e backups

O que a troca faz, nesta ordem:

1. Pré-condições: plugin completo (`entrada.py versao` responde), pasta do projeto
   confiável no Claude Code (`hasTrustDialogAccepted` no `.claude.json`; sem ela o
   marketplace do projeto é ignorado sem aviso), nenhuma sessão `retomando` e o
   `settings.json` do projeto (rastreado no git) já sem ganchos manuais. `--forcar`
   ignora a retomada e a confiança; `--editar-rastreado` edita o arquivo rastreado.
2. Para o timer da continuidade (o verificador antigo não lê o kill switch) e confere
   de novo que não há retomada; liga o kill switch (`<CLAUDE_CONFIG_DIR>/roteador-desligado`).
3. Backup (modo 600) de cada arquivo que muda, com `manifesto.json` (caminho, sha256
   antes e depois, modo, dono).
4. Settings global: tira os ganchos manuais do roteador e da continuidade (os que
   chamam `.claude/hooks/roteador.py` ou `.claude/hooks/continuidade.py`); o resto fica.
   Sai ANTES de o plugin entrar (plano, riscos: gancho duplicado).
5. `settings.local.json` do projeto (ignorado pelo git, próprio da máquina): marketplace
   local (`extraKnownMarketplaces`), `enabledPlugins` e `statusLine` = `entrada.py status-linha`.
6. Unit do timer: o primeiro `ExecStart` passa a `entrada.py verificar`, com
   `CLAUDE_PROJECT_DIR` e `KillMode=process` (D11); `daemon-reload` e o timer de volta.
7. Desliga o kill switch e imprime o checklist de validação (`docs/migracao-vps.md`).

Qualquer erro entre 3 e 6 restaura o backup na hora; se a restauração falhar, o kill
switch fica LIGADO (o motor novo mudo) e a mensagem diz o que restaurar à mão.
`--reverter` recusa arquivo mudado depois da troca (`--forcar` restaura assim mesmo).
`--sem-timer` não toca na unit nem no systemctl; `--sem-recarregar` não chama o
systemctl (testes). Só biblioteca padrão.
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
RE_ENV_SEGREDO = re.compile(r"^(Environment=\"?[A-Za-z0-9_]*(?:KEY|TOKEN|SECRET|SENHA|PASSWORD|PASS)[A-Za-z0-9_]*=).*$",
                            re.M | re.I)


class ErroTroca(Exception):
    pass


# ------------------------------------------------------------------ caminhos
def config_claude() -> Path:
    base = (os.environ.get("CLAUDE_CONFIG_DIR") or "").strip()
    return Path(base).expanduser() if base else Path.home() / ".claude"


def kill_switch() -> Path:
    return config_claude() / ARQ_DESLIGADO


def claude_json_padrao() -> Path:
    base = (os.environ.get("CLAUDE_CONFIG_DIR") or "").strip()
    return Path(base).expanduser() / ".claude.json" if base else Path.home() / ".claude.json"


# ------------------------------------------------------------------ arquivos
def ler_json(caminho: Path) -> dict:
    if not caminho.exists():
        return {}
    dados = json.loads(caminho.read_text(encoding="utf-8"))
    if not isinstance(dados, dict):
        raise ErroTroca(f"{caminho}: não é um objeto JSON")
    return dados


def texto_json(dados: dict) -> str:
    return json.dumps(dados, ensure_ascii=False, indent=2) + "\n"


def _dono_de(caminho: Path) -> tuple[int, int] | None:
    alvo = caminho if caminho.exists() else caminho.parent
    try:
        st = alvo.stat()
    except OSError:
        return None
    return st.st_uid, st.st_gid


def _aplicar_dono(caminho: Path, dono: tuple[int, int] | None) -> None:
    if dono and hasattr(os, "chown") and os.geteuid() == 0:
        os.chown(caminho, *dono)


def gravar_atomico(caminho: Path, texto: str, modo: int | None = None) -> None:
    """Temporário + `replace`, preservando modo e dono (ou herdando o dono da pasta)."""
    caminho.parent.mkdir(parents=True, exist_ok=True)
    if modo is None:
        modo = (caminho.stat().st_mode & 0o777) if caminho.exists() else 0o600
    dono = _dono_de(caminho)
    tmp = caminho.with_name(f".{caminho.name}.{os.getpid()}.tmp")
    tmp.write_text(texto, encoding="utf-8")
    os.chmod(tmp, modo)
    _aplicar_dono(tmp, dono)
    os.replace(tmp, caminho)


def sha256(caminho: Path) -> str | None:
    return hashlib.sha256(caminho.read_bytes()).hexdigest() if caminho.exists() else None


def rastreado_no_git(caminho: Path) -> bool:
    """Rastreado? Fora de repositório = não; qualquer outro erro do git levanta (não chuta)."""
    pasta = caminho.parent
    try:
        dentro = subprocess.run(["git", "-C", str(pasta), "rev-parse", "--is-inside-work-tree"],
                                capture_output=True, text=True, timeout=30, check=False)
        if dentro.returncode != 0:
            # "not a git repository" só vale sem `.git` à vista (um `.git` quebrado dá a mesma mensagem).
            if "not a git repository" in dentro.stderr and not any(
                    (p / ".git").exists() for p in (pasta, *pasta.parents)):
                return False
            raise ErroTroca(f"git falhou em {pasta}: {dentro.stderr.strip()[:200]}")
        feito = subprocess.run(["git", "-C", str(pasta), "ls-files", "--error-unmatch", caminho.name],
                               capture_output=True, text=True, timeout=30, check=False)
    except FileNotFoundError:
        if any((p / ".git").exists() for p in (pasta, *pasta.parents)):
            raise ErroTroca(f"{pasta} está num repositório git e o git não foi encontrado") from None
        return False
    except subprocess.SubprocessError as erro:
        raise ErroTroca(f"git falhou em {pasta}: {erro}") from erro
    if feito.returncode in (0, 1):
        return feito.returncode == 0
    raise ErroTroca(f"git ls-files falhou em {pasta}: {feito.stderr.strip()[:200]}")


# ------------------------------------------------------------------ ganchos
def legado(handler: dict) -> bool:
    partes = [str(handler.get("command") or "")] + [str(a) for a in handler.get("args") or []]
    return any(RE_LEGADO.search(p) for p in partes)


def contar_legados(settings: dict) -> int:
    return sum(1 for grupos in (settings.get("hooks") or {}).values() for g in grupos or []
               for h in g.get("hooks") or [] if legado(h))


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


def settings_local_novo(settings: dict, plugin: Path) -> dict:
    """O que é desta máquina: marketplace local, plugin habilitado e linha de status."""
    novo = json.loads(json.dumps(settings))
    novo["statusLine"] = {"type": "command", "command": comando_status_linha(plugin), "padding": 0}
    novo.setdefault("extraKnownMarketplaces", {})[MARKETPLACE] = {
        "source": {"source": "directory", "path": str(plugin)}
    }
    novo.setdefault("enabledPlugins", {})[f"{PLUGIN}@{MARKETPLACE}"] = True
    return novo


def unit_nova(texto: str, plugin: Path, projeto: Path) -> str:
    """Troca o primeiro `ExecStart` não vazio e tira os demais; garante `CLAUDE_PROJECT_DIR` e
    `KillMode=process`. O resto da unit fica como está."""
    exec_novo = f'ExecStart=/usr/bin/python3 -I "{plugin / "python" / "entrada.py"}" verificar'
    removiveis = ("Environment=CLAUDE_PROJECT_DIR=", 'Environment="CLAUDE_PROJECT_DIR=', "KillMode=", "ExecStart=")
    saida, trocou = [], False
    for ln in texto.splitlines():
        if ln.startswith("ExecStart=") and ln.strip() != "ExecStart=" and not trocou:
            saida += [f'Environment="CLAUDE_PROJECT_DIR={projeto}"', exec_novo, "KillMode=process"]
            trocou = True
        elif not ln.startswith(removiveis):
            saida.append(ln)
    if not trocou:
        raise ErroTroca("a unit não tem ExecStart")
    return "\n".join(saida) + "\n"


# ------------------------------------------------------------------ plano
def _texto(caminho: Path) -> str | None:
    return caminho.read_text(encoding="utf-8") if caminho.exists() else None


def planejar(a) -> tuple[list[tuple[Path, str | None, str, str]], list[str]]:
    """Mudanças (arquivo, texto atual, texto novo, resumo) e avisos.

    Um arquivo só entra quando muda de fato (comparação do JSON, não do texto: um
    settings com outra formatação e sem ganchos manuais não é regravado).
    """
    mudancas, avisos = [], []
    atual_g = ler_json(a.settings_global)
    novo_g, rem_g = tirar_legados(atual_g)
    if novo_g != atual_g:
        mudancas.append((a.settings_global, _texto(a.settings_global), texto_json(novo_g),
                         f"{rem_g} gancho(s) manual(is) removido(s)"))
    atual_p = ler_json(a.settings_projeto)
    novo_p, rem_p = tirar_legados(atual_p)
    if rem_p:
        if not a.editar_rastreado and rastreado_no_git(a.settings_projeto):
            avisos.append(
                f"{a.settings_projeto} é rastreado no git e ainda tem {rem_p} gancho(s) manual(is): remova-os por "
                "commit no repositório (PR) antes da troca, ou use --editar-rastreado (deixa o checkout sujo)")
        else:
            mudancas.append((a.settings_projeto, _texto(a.settings_projeto), texto_json(novo_p),
                             f"{rem_p} gancho(s) manual(is) removido(s)"))
    atual_l = ler_json(a.settings_local)
    novo_l = settings_local_novo(atual_l, a.plugin)
    if novo_l != atual_l:
        mudancas.append((a.settings_local, _texto(a.settings_local), texto_json(novo_l),
                         "plugin habilitado; statusLine novo"))
    if not a.sem_timer:
        if not a.unit.exists():
            raise ErroTroca(f"unit não encontrada: {a.unit} (use --sem-timer)")
        atual_u = a.unit.read_text(encoding="utf-8")
        novo_u = unit_nova(atual_u, a.plugin, a.projeto)
        if novo_u != atual_u:
            mudancas.append((a.unit, atual_u, novo_u, "verificar pelo ponto de entrada"))
        dropins = a.unit.with_name(a.unit.name + ".d")
        if dropins.is_dir() and any(dropins.glob("*.conf")):
            avisos.append(f"há drop-ins em {dropins}: confira se algum redefine ExecStart")
    return mudancas, avisos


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
    versao = feito.stdout.strip()
    # Os ganchos do plugin preferem `bin/roteador` (motor Rust) e recuam para o Python sem
    # ele. Binário presente e quebrado deixaria as sessões sem gancho: recusa a troca.
    binario = binario_do_plugin(plugin)
    if binario is not None:
        try:
            feito = subprocess.run([str(binario), "versao"], capture_output=True, text=True, timeout=30,
                                   check=False)
        except (OSError, subprocess.SubprocessError) as erro:
            raise ErroTroca(f"{binario} versao não executou: {erro}") from erro
        if feito.returncode != 0:
            raise ErroTroca(f"{binario} versao falhou: {feito.stderr.strip()[:300]}")
        versao += f"; ganchos pelo binário {binario} ({feito.stdout.strip()})"
    else:
        versao += "; sem bin/roteador: ganchos pelo motor Python"
    return versao


def binario_do_plugin(plugin: Path) -> Path | None:
    """`bin/roteador` (ou `.exe`) executável do plugin, que os ganchos usam quando existe."""
    for nome in ("roteador", "roteador.exe"):
        candidato = plugin / "bin" / nome
        if candidato.is_file() and os.access(candidato, os.X_OK):
            return candidato
    return None


def pasta_confiavel(claude_json: Path, projeto: Path) -> bool:
    """`hasTrustDialogAccepted` do projeto (ou de uma pasta acima) no `.claude.json`."""
    try:
        dados = json.loads(claude_json.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return False
    projetos = dados.get("projects") if isinstance(dados, dict) else None
    if not isinstance(projetos, dict):
        return False
    alvo = projeto.resolve()
    for pasta in (alvo, *alvo.parents):
        item = projetos.get(str(pasta))
        if isinstance(item, dict) and item.get("hasTrustDialogAccepted") is True:
            return True
    return False


def retomadas_em_curso() -> list[str]:
    base = (os.environ.get("ROTEADOR_CONTINUIDADE_DIR") or "").strip()
    pasta = Path(base).expanduser() if base else config_claude() / "roteador-continuidade"
    try:
        estado = json.loads((pasta / "estado.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return []
    return [sid for sid, s in (estado.get("sessoes") or {}).items()
            if isinstance(s, dict) and s.get("situacao") == "retomando"]


# ------------------------------------------------------------------ exibição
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
        texto = RE_ENV_SEGREDO.sub(r"\1<oculto>", texto)
    return _mascarar(texto)


def mostrar_diffs(mudancas, avisos) -> None:
    for aviso in avisos:
        print(f"AVISO: {aviso}\n")
    if not mudancas:
        print("nada a mudar: a troca já foi aplicada")
        return
    for arquivo, atual, novo, resumo in mudancas:
        print(f"== {arquivo} ({resumo})")
        sys.stdout.writelines(difflib.unified_diff(
            _para_exibir(atual).splitlines(True), _para_exibir(novo).splitlines(True),
            f"{arquivo} (atual)", f"{arquivo} (novo)"))
        print()


# ------------------------------------------------------------------ backup
# Chaves que a troca põe no `settings.local.json`. O Claude Code grava ali também as
# permissões aprovadas na sessão, então a reversão desse arquivo é por chave: só o que a
# troca acrescentou volta ao valor anterior, o resto (gravado depois) fica.
CHAVES_LOCAIS = (("statusLine",), ("extraKnownMarketplaces", MARKETPLACE), ("enabledPlugins", f"{PLUGIN}@{MARKETPLACE}"))
AUSENTE = {"__ausente__": True}


def _pegar(dados: dict, caminho: tuple[str, ...]):
    for chave in caminho:
        if not isinstance(dados, dict) or chave not in dados:
            return AUSENTE
        dados = dados[chave]
    return dados


def _repor(dados: dict, caminho: tuple[str, ...], valor) -> None:
    *pais, ultima = caminho
    alvo = dados
    for chave in pais:
        if valor == AUSENTE and not isinstance(alvo.get(chave), dict):
            return
        alvo = alvo.setdefault(chave, {})
    if valor == AUSENTE:
        alvo.pop(ultima, None)
        if pais and not alvo:
            _repor(dados, tuple(pais), AUSENTE)
    else:
        alvo[ultima] = valor


def fazer_backup(a, mudancas) -> Path:
    momento = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
    a.backups.mkdir(parents=True, exist_ok=True, mode=0o700)
    pasta = a.backups / f"{momento}-{os.getpid()}"
    pasta.mkdir(mode=0o700)
    manifesto = {"criado_em": momento, "kill_switch_antes": kill_switch().exists(), "arquivos": []}
    for i, (arquivo, atual, novo, _resumo) in enumerate(mudancas):
        item = {"original": str(arquivo), "existia": atual is not None,
                "sha256": hashlib.sha256(atual.encode("utf-8")).hexdigest() if atual is not None else None,
                "sha256_depois": hashlib.sha256(novo.encode("utf-8")).hexdigest()}
        if arquivo == a.settings_local:
            anterior = json.loads(atual) if atual else {}
            item["chaves"] = [{"caminho": list(c), "antes": _pegar(anterior, c)} for c in CHAVES_LOCAIS]
        if atual is not None:
            st = arquivo.stat()
            copia = pasta / f"{i:02d}-{arquivo.name}"
            copia.write_text(atual, encoding="utf-8")
            os.chmod(copia, 0o600)
            item.update(copia=copia.name, modo=oct(st.st_mode & 0o777), dono=[st.st_uid, st.st_gid])
        manifesto["arquivos"].append(item)
    gravar_atomico(pasta / "manifesto.json", texto_json(manifesto), 0o600)
    return pasta


def ler_manifesto(pasta: Path) -> dict:
    try:
        manifesto = ler_json(pasta / "manifesto.json")
    except ValueError as erro:
        raise ErroTroca(f"{pasta}: manifesto ilegível ({erro})") from erro
    if not manifesto.get("arquivos"):
        raise ErroTroca(f"{pasta}: sem manifesto.json")
    return manifesto


def validar_backup(pasta: Path, forcar: bool) -> list[dict]:
    """Confere manifesto e TODAS as cópias antes de tocar em qualquer arquivo."""
    itens = ler_manifesto(pasta)["arquivos"]
    mudados = []
    for item in itens:
        if item.get("existia"):
            copia = pasta / str(item.get("copia"))
            if sha256(copia) != item.get("sha256"):
                raise ErroTroca(f"cópia ausente ou corrompida: {copia} (nada foi restaurado)")
        if item.get("chaves") is not None:
            continue  # reversão por chave: mudança posterior não se perde
        atual = sha256(Path(item["original"]))
        if item.get("sha256_depois") and atual not in (item["sha256_depois"], item.get("sha256")):
            mudados.append(item["original"])
    if mudados and not forcar:
        raise ErroTroca("mudaram depois da troca e seriam perdidos: " + ", ".join(mudados)
                        + " (confira o diff contra o backup; --forcar restaura assim mesmo)")
    return itens


def _restaurar_inteiro(pasta: Path, item: dict, original: Path) -> None:
    if item.get("existia"):
        tmp = original.with_name(f".{original.name}.{os.getpid()}.tmp")
        shutil.copy2(pasta / item["copia"], tmp)
        os.chmod(tmp, int(item.get("modo") or "0o600", 8))
        _aplicar_dono(tmp, tuple(item["dono"]) if item.get("dono") else None)
        os.replace(tmp, original)
    elif original.exists():
        original.unlink()


def restaurar(pasta: Path, forcar: bool = False) -> list[str]:
    itens = validar_backup(pasta, forcar)
    feitos = []
    for item in itens:
        original = Path(item["original"])
        if item.get("chaves") is not None and sha256(original) not in (item["sha256_depois"], None):
            # Mudou depois da troca (ex.: permissões aprovadas): só as chaves da troca voltam.
            dados = ler_json(original)
            for chave in item["chaves"]:
                _repor(dados, tuple(chave["caminho"]), chave["antes"])
            if dados or item.get("existia"):
                gravar_atomico(original, texto_json(dados))
            else:
                original.unlink()
            feitos.append(f"{original} (só as chaves da troca)")
            continue
        _restaurar_inteiro(pasta, item, original)
        feitos.append(str(original))
    return feitos


def ultimo_backup(backups: Path) -> Path | None:
    """O mais recente pelo instante (com microssegundos) no nome, não pelo pid."""
    if not backups.exists():
        return None
    pastas = [p for p in backups.glob("*") if (p / "manifesto.json").exists()]
    return max(pastas, key=lambda p: (p.name.split("-")[0], p.stat().st_mtime), default=None)


# ------------------------------------------------------------------ systemd
def _systemctl(a, *args: str, verificar: bool = True) -> subprocess.CompletedProcess | None:
    if a.sem_timer or a.sem_recarregar:
        return None
    return subprocess.run(["systemctl", *args], capture_output=True, text=True, timeout=60, check=verificar)


def _timer(a) -> str:
    return a.unit.with_suffix(".timer").name


def parar_timer(a) -> bool:
    """Para o timer e SÓ DEPOIS confere o serviço (o timer pode disparar entre as duas
    coisas); com uma verificação rodando, religa o timer e recusa. Devolve se ele estava ativo."""
    ativo = _systemctl(a, "is-active", _timer(a), verificar=False)
    if ativo is None:
        return False
    estava = ativo.stdout.strip() == "active"
    if estava:
        _systemctl(a, "stop", _timer(a))
    servico = _systemctl(a, "is-active", a.unit.name, verificar=False)
    if servico is not None and servico.stdout.strip() in ("active", "activating", "deactivating"):
        if estava:
            _systemctl(a, "start", _timer(a), verificar=False)
        raise ErroTroca(f"{a.unit.name} está rodando agora; tente de novo em alguns minutos")
    return estava


def religar_timer(a, estava: bool) -> None:
    _systemctl(a, "daemon-reload")
    if estava:
        _systemctl(a, "start", _timer(a))


# ------------------------------------------------------------------ ações
def aplicar(a) -> int:
    print(f"plugin: {conferir_plugin(a.plugin)}")
    if not a.forcar and not pasta_confiavel(a.claude_json, a.projeto):
        raise ErroTroca(f"{a.projeto} não está marcada como confiável em {a.claude_json}: abra uma sessão "
                        "interativa lá e aceite o diálogo (sem isso o plugin do projeto é ignorado); --forcar ignora")
    mudancas, avisos = planejar(a)
    bloqueios = [x for x in avisos if "rastreado no git" in x]
    if bloqueios:
        raise ErroTroca(bloqueios[0])
    if not mudancas:
        print("nada a mudar: a troca já foi aplicada")
        return 0
    chave = kill_switch()
    ligada_por_mim = False
    timer_estava = False
    backup = None
    restaurado = True
    try:
        timer_estava = parar_timer(a)
        rodando = retomadas_em_curso()
        if rodando and not a.forcar:
            raise ErroTroca(f"sessão sendo retomada agora ({', '.join(rodando)}); espere terminar ou use --forcar")
        if not chave.exists():
            chave.parent.mkdir(parents=True, exist_ok=True)
            chave.touch()
            ligada_por_mim = True
        # Plano de novo, já com o timer parado e o kill switch ligado: o que foi gravado
        # entre a primeira leitura e agora entra no cálculo em vez de se perder.
        mudancas, avisos = planejar(a)
        for aviso in avisos:
            print(f"AVISO: {aviso}")
        if not mudancas:
            print("nada a mudar: a troca já foi aplicada")
            return 0
        backup = fazer_backup(a, mudancas)
        print(f"backup: {backup}")
        for arquivo, atual, novo, resumo in mudancas:
            if _texto(arquivo) != atual:
                raise ErroTroca(f"{arquivo} mudou durante a troca; rode de novo")
            gravar_atomico(arquivo, novo)
            print(f"gravado: {arquivo} ({resumo})")
        _systemctl(a, "daemon-reload")
    except Exception as erro:
        if backup is not None:
            try:
                restaurar(backup, forcar=True)
            except Exception as erro_restauro:  # noqa: BLE001
                restaurado = False
                try:
                    religar_timer(a, timer_estava)
                    timer = "o timer foi religado"
                except Exception:  # noqa: BLE001
                    timer = f"o timer ficou PARADO (systemctl start {_timer(a)})"
                raise ErroTroca(
                    f"troca falhou ({erro}) e a restauração também ({erro_restauro}). O kill switch ficou LIGADO "
                    f"({chave}) e {timer}; restaure à mão a partir de {backup}") from erro
        msg = f"troca desfeita (backup restaurado): {erro}" if backup is not None else str(erro)
        raise ErroTroca(msg) from erro
    finally:
        if restaurado:
            try:
                religar_timer(a, timer_estava)
            except Exception as erro:  # noqa: BLE001
                print(f"AVISO: não religuei o timer ({erro}); rode systemctl start {_timer(a)}", file=sys.stderr)
            if ligada_por_mim:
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
    pasta = Path(pasta)
    manifesto = ler_manifesto(pasta)
    timer_estava = parar_timer(a)
    try:
        for arquivo in restaurar(pasta, a.forcar):
            print(f"restaurado: {arquivo}")
    finally:
        religar_timer(a, timer_estava)
    # Só apaga o kill switch se não estava ligado antes da troca (ligado de propósito, fica).
    if not manifesto.get("kill_switch_antes"):
        kill_switch().unlink(missing_ok=True)
    print("ganchos antigos de volta; abra uma sessão nova para conferir")
    return 0


def status(a) -> int:
    for nome, caminho in (("global", a.settings_global), ("projeto", a.settings_projeto),
                          ("local", a.settings_local)):
        dados = ler_json(caminho)
        plugin = bool((dados.get("enabledPlugins") or {}).get(f"{PLUGIN}@{MARKETPLACE}"))
        print(f"{nome:8} {caminho}: {contar_legados(dados)} gancho(s) manual(is); "
              f"plugin {'habilitado' if plugin else 'não habilitado'}")
    if not a.sem_timer and a.unit.exists():
        exec_ = next((ln for ln in a.unit.read_text(encoding="utf-8").splitlines() if ln.startswith("ExecStart=")), "?")
        print(f"timer    {a.unit}: {exec_}")
    binario = binario_do_plugin(a.plugin)
    print(f"binário  {binario or a.plugin / 'bin' / 'roteador'}: "
          f"{'presente (ganchos do plugin pelo Rust)' if binario else 'AUSENTE (ganchos do plugin pelo Python)'}")
    print(f"confiança da pasta: {'sim' if pasta_confiavel(a.claude_json, a.projeto) else 'NÃO'} ({a.claude_json})")
    print(f"kill switch: {'LIGADO' if kill_switch().exists() else 'desligado'} ({kill_switch()})")
    print(f"último backup: {ultimo_backup(a.backups) or 'nenhum'}")
    return 0


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(prog="trocar-ganchos-vps.sh", description=__doc__.split("\n\n")[0])
    modo = p.add_mutually_exclusive_group()
    modo.add_argument("--seco", action="store_true", help="mostra o que mudaria (padrão)")
    modo.add_argument("--aplicar", action="store_true")
    modo.add_argument("--reverter", nargs="?", const="", metavar="PASTA")
    modo.add_argument("--status", action="store_true")
    p.add_argument("--settings-global", type=Path, default=None)
    p.add_argument("--projeto", type=Path, default=PROJETO_PADRAO)
    p.add_argument("--plugin", type=Path, default=REPO)
    p.add_argument("--unit", type=Path, default=UNIT_PADRAO)
    p.add_argument("--backups", type=Path, default=None)
    p.add_argument("--claude-json", type=Path, default=None, help="onde ler a confiança da pasta")
    p.add_argument("--sem-timer", action="store_true", help="não mexe na unit nem no systemctl")
    p.add_argument("--sem-recarregar", action="store_true", help="não chama o systemctl")
    p.add_argument("--editar-rastreado", action="store_true",
                   help="edita o settings.json rastreado do projeto (deixa o checkout sujo)")
    p.add_argument("--forcar", action="store_true",
                   help="ignora retomada em curso e confiança da pasta; no --reverter, restaura arquivo mudado")
    a = p.parse_args(argv)
    a.plugin = a.plugin.resolve()
    a.settings_global = a.settings_global or config_claude() / "settings.json"
    a.settings_projeto = a.projeto / ".claude" / "settings.json"
    a.settings_local = a.projeto / ".claude" / "settings.local.json"
    a.backups = a.backups or config_claude() / "roteador-troca-backups"
    a.claude_json = a.claude_json or claude_json_padrao()
    a.pasta = Path(a.reverter) if a.reverter else None
    try:
        if a.aplicar:
            return aplicar(a)
        if a.reverter is not None:
            return reverter(a)
        if a.status:
            return status(a)
        print("modo seco: nada é gravado (use --aplicar para trocar)\n")
        mostrar_diffs(*planejar(a))
        return 0
    except ErroTroca as erro:
        print(f"erro: {erro}", file=sys.stderr)
        return 1
    except (OSError, subprocess.SubprocessError, ValueError) as erro:
        print(f"erro: {erro}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
