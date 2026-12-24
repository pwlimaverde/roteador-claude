"""Roteador de modelo + seletor de skill (gancho UserPromptSubmit).

Contrato (documentado em `.context/docs/tooling.md`, para permitir portar):
- stdin: JSON do Claude Code (`prompt`, `session_id`, ...).
- stdout: JSON `hookSpecificOutput.additionalContext` ou nada.
- Efeitos: uma linha em `.claude/roteador/decisoes.jsonl` e o texto pronto da
  linha de status em `.claude/roteador/status.txt`.

Uma única chamada ao Jev por mensagem decide nível, especialista, skill,
risco, continuação e se o entregável é texto. A política fica no código
(`decidir`), com limiares em `.claude/roteador.config.json`.

Modos (`.claude/roteador/modo`): `on` (delegação + skill; a sessão principal
só coordena, ver `REGRA_COORDENADOR`), `skills` (só a skill) e `off`. Sem o
arquivo, vale `modo_padrao` da configuração.

Uso fora do gancho: `roteador.py --cli on|skills|off|status|status-linha`
(`status-linha` lê o JSON do `statusLine` no stdin e mostra a linha da sessão).
"""

from __future__ import annotations

import json
import os
import re
import socket
import sys
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path

_INICIO = time.perf_counter()

sys.path.insert(0, str(Path(__file__).resolve().parent))
import armazem  # noqa: E402 - mesmo diretório; só biblioteca padrão
import caminhos  # noqa: E402
import tarefas  # noqa: E402 - identidade de tarefa (fase 3)

# Caminhos resolvidos a partir do script (ou do ambiente), nunca do CWD.
# Variáveis e padrões em `caminhos.py`.
CLAUDE_DIR = caminhos.home()
RAIZ = caminhos.raiz()  # smart-agent-config/ no monorepo de origem
DIR_ESTADO = caminhos.estado()
ARQ_CONFIG = caminhos.config()
ARQ_MODO = DIR_ESTADO / "modo"
ARQ_LOG = DIR_ESTADO / "decisoes.jsonl"
ARQ_STATUS = DIR_ESTADO / "status.txt"
ARQ_CATALOGO = DIR_ESTADO / "catalogo.json"
DIR_SESSOES = DIR_ESTADO / "sessoes"
TRAVA_SESSOES = DIR_ESTADO / "sessoes.lock"
DIR_CATALOGO = caminhos.catalogo()
DIR_SKILLS = DIR_CATALOGO / "skills"
DIR_AGENTES = DIR_CATALOGO / "agents"
ARQ_WORKFLOW = DIR_CATALOGO / "workflow" / "status.yaml"
MODOS = ("on", "skills", "off")

# Máquina que escreve o status: o mesmo repositório roda no PC e no VPS, e o
# prefixo deixa claro de onde veio cada linha. ROTEADOR_MACHINE tem precedência
# (o hostname do VPS Hostinger, srv1321059, não contém "vps").
MACHINE_PREFIX = os.getenv("ROTEADOR_MACHINE") or (
    "VPS" if "vps" in socket.gethostname().lower() else "LOCAL"
)
# Largura fixa para LOCAL e VPS alinharem na linha de status.
_ROTULO_MAQUINA = f"[{MACHINE_PREFIX.upper()}]".ljust(8)


# ------------------------------------------------------------ utilidades
def carregar_config() -> dict:
    return json.loads(ARQ_CONFIG.read_text(encoding="utf-8"))


def ler_modo(config: dict) -> str:
    try:
        modo = ARQ_MODO.read_text(encoding="utf-8").strip()
    except OSError:
        return config.get("modo_padrao", "skills")
    return modo if modo in MODOS else config.get("modo_padrao", "skills")


_PADROES_SEGREDO = [
    (re.compile(r"-----BEGIN[\s\S]*?-----END[^-]*-----"), "<chave-pem>"),
    (
        re.compile(r"\b(?:postgres(?:ql)?|redis|rediss|mysql|mongodb(?:\+srv)?|amqp)://\S+", re.I),
        "<url-banco>",
    ),
    (re.compile(r"\bhttps?://[^\s/@]+:[^\s/@]+@\S+", re.I), "<url-com-credencial>"),
    (
        re.compile(r"\b(?:sk-|ghp_|gho_|ghs_|github_pat_|xox[abp]-|AKIA)[A-Za-z0-9_\-]{10,}"),
        "<token>",
    ),
    # Só `chave=valor`/`chave: valor`: "trocar a senha do usuário" fica intacto.
    (
        re.compile(r"(?i)\b(api[_-]?key|token|secret|senha|password|passwd)\s*[:=]\s*\S+"),
        r"\1=<segredo>",
    ),
    (re.compile(r"(?i)\bbearer\s+\S+"), "Bearer <segredo>"),
    (re.compile(r"\b[\w.+-]+@[\w-]+(?:\.[\w-]+)+\b"), "<usuario@host>"),
    (re.compile(r"\b\d{1,3}(?:\.\d{1,3}){3}(?::\d+)?\b"), "<ip>"),
    (re.compile(r"\b[A-Za-z0-9_\-]{40,}\b"), "<valor-longo>"),
]


def mascarar(texto: str) -> str:
    """Remove o que parece segredo antes de sair da máquina ou ir para o log."""
    for padrao, troca in _PADROES_SEGREDO:
        texto = padrao.sub(troca, texto)
    return texto


def _frontmatter(caminho: Path) -> dict:
    """Lê `chave: valor` do frontmatter YAML simples (sem dependências)."""
    try:
        texto = caminho.read_text(encoding="utf-8")
    except OSError:
        return {}
    if not texto.startswith("---"):
        return {}
    fim = texto.find("\n---", 3)
    if fim < 0:
        return {}
    dados: dict = {}
    for linha in texto[3:fim].splitlines():
        if ":" not in linha or linha.startswith((" ", "\t", "#")):
            continue
        chave, valor = linha.split(":", 1)
        dados[chave.strip()] = valor.strip().strip('"').strip("'")
    return dados


def catalogo() -> dict:
    """Skills e especialistas, com cache invalidado pelo mtime das pastas."""
    arquivos = sorted(DIR_SKILLS.glob("*/SKILL.md")) + sorted(DIR_AGENTES.glob("*.md"))
    assinatura = max((p.stat().st_mtime for p in arquivos), default=0.0)
    assinatura = max(assinatura, DIR_SKILLS.stat().st_mtime if DIR_SKILLS.exists() else 0.0)
    try:
        cache = json.loads(ARQ_CATALOGO.read_text(encoding="utf-8"))
        if cache.get("assinatura") == assinatura:
            return cache
    except (OSError, ValueError):
        pass
    skills = {}
    for caminho in sorted(DIR_SKILLS.glob("*/SKILL.md")):
        meta = _frontmatter(caminho)
        if meta.get("description"):
            skills[caminho.parent.name] = meta["description"]
    especialistas = {}
    for caminho in sorted(DIR_AGENTES.glob("*.md")):
        meta = _frontmatter(caminho)
        if meta.get("type") == "agent" and meta.get("name"):
            especialistas[meta["name"]] = meta.get("description", "")
    especialistas["general-purpose"] = (
        "Generic agent for research and multi-step tasks that fit no specialist"
    )
    dados = {"assinatura": assinatura, "skills": skills, "especialistas": especialistas}
    try:
        DIR_ESTADO.mkdir(parents=True, exist_ok=True)
        ARQ_CATALOGO.write_text(json.dumps(dados, ensure_ascii=False), encoding="utf-8")
    except OSError:
        pass
    return dados


def fase_ativa() -> str | None:
    """Fase PREVC em andamento, lida do status.yaml do dotcontext."""
    try:
        texto = ARQ_WORKFLOW.read_text(encoding="utf-8")
    except OSError:
        return None
    m = re.search(r"^\s*current_phase:\s*([PREVC])\b", texto, re.M)
    if not m:
        return None
    fase = m.group(1)
    bloco = re.search(rf"^\s{{2}}{fase}:\s*\n((?:\s{{4}}.*\n?)+)", texto, re.M)
    status = re.search(r"status:\s*([\w-]+)", bloco.group(1)) if bloco else None
    if status and status.group(1).startswith(("completed", "filled", "skipped")):
        return None
    return fase


# ------------------------------------------------------- estado por sessão
# `sessoes/<sid>.json` guarda a última decisão da sessão, a última com nível
# perguntado, o texto da linha de status e as skills já indicadas (plano 49, item
# 2.4). Leitura O(1) e sem janela: o `decisoes.jsonl` vira só auditoria (defeitos
# 10 e 12, N4 e N6).
_RE_SID = re.compile(r"[A-Za-z0-9][A-Za-z0-9_-]{0,127}")
# Campos da decisão que vão para o estado da sessão (o registro completo fica no log).
CAMPOS_SESSAO = (
    "horario", "modo", "atalho", "mensagem", "nivel_final", "modelo", "especialista", "skill",
    "skill_chance", "entregavel_texto", "retomar", "falha", "comando", "jev_ms", "nivel_confianca",
    "escalada", "tarefa_id",
)


def arquivo_sessao(session_id: str | None) -> Path | None:
    return DIR_SESSOES / f"{session_id}.json" if session_id and _RE_SID.fullmatch(session_id) else None


def ler_sessao(session_id: str | None) -> dict | None:
    arq = arquivo_sessao(session_id)
    return armazem.ler_json(arq) if arq else None


def atualizar_sessao(session_id: str | None, mudar) -> dict | None:
    """Lê, aplica `mudar(estado)` e grava a sessão sob a trava. Erro de E/S é ignorado."""
    arq = arquivo_sessao(session_id)
    if arq is None:
        return None
    try:
        with armazem.trava(TRAVA_SESSOES, espera_s=2):
            estado = armazem.ler_json(arq) or {"sid": session_id}
            mudar(estado)
            estado["atualizado_em"] = datetime.now(timezone.utc).isoformat(timespec="seconds")
            armazem.gravar_json(arq, estado)
            return estado
    except (OSError, TimeoutError):
        return None


def registrar_sessao(registro: dict, status: str | None) -> None:
    """Grava a decisão desta mensagem no estado da sessão."""
    resumo_decisao = {k: registro.get(k) for k in CAMPOS_SESSAO if registro.get(k) is not None}

    def mudar(estado: dict) -> None:
        estado["ultima"] = resumo_decisao
        if registro.get("nivel_final") in _ORDEM:
            estado["ultima_roteada"] = resumo_decisao
        if status is not None:
            estado["status"] = status
        if registro.get("skill") and registro.get("injetado", "").startswith(("caminho", "delegacao+caminho")):
            indicadas = estado.setdefault("skills_indicadas", [])
            if registro["skill"] not in indicadas:
                indicadas.append(registro["skill"])
        if registro.get("regras_injetadas"):
            estado["regras"] = {"modo": registro.get("modo"), "em": registro.get("horario")}
        if tarefas.valido(registro.get("tarefa_id")):
            estado["tarefa_corrente"] = registro["tarefa_id"]

    atualizar_sessao(registro.get("session_id"), mudar)


# ------------------------------------------------------------- registro
def ler_ultima_decisao(session_id: str | None = None, *, so_roteadas: bool = False) -> dict | None:
    """Última decisão da sessão (`sessoes/<sid>.json`); sem `session_id`, a última do log.

    Sessões em paralelo não herdam a tarefa uma da outra. Com `so_roteadas`, só
    decisões com nível perguntado (sem atalhos `>>`, `/comando`, modo `off` nem modo
    `skills`). Sessão sem arquivo (anterior à fase 2) cai na leitura do log.
    """
    sessao = ler_sessao(session_id) if session_id else None
    # Só confia no arquivo depois da primeira decisão gravada nele: o `SessionStart`
    # cria o arquivo só com as regras, e a sessão antiga ainda tem a decisão no log.
    if sessao is not None and "ultima" in sessao:
        return sessao.get("ultima_roteada" if so_roteadas else "ultima")
    try:
        with ARQ_LOG.open("rb") as arq:
            arq.seek(0, os.SEEK_END)
            tamanho = arq.tell()
            arq.seek(max(0, tamanho - 65536))
            linhas = arq.read().decode("utf-8", "replace").strip().splitlines()
    except OSError:
        return None
    for linha in reversed(linhas):
        try:
            d = json.loads(linha)
        except ValueError:
            continue
        if d.get("atalho") == "retorno_interno":
            continue
        if so_roteadas and d.get("nivel_final") not in _ORDEM:
            continue
        if session_id is None or d.get("session_id") == session_id:
            return d
    return None


def skill_ja_indicada(session_id: str, skill: str) -> bool:
    """Se esta skill já foi indicada nesta sessão (evita repetir a instrução)."""
    sessao = ler_sessao(session_id)
    if sessao is not None and "ultima" in sessao:
        return skill in (sessao.get("skills_indicadas") or [])
    try:
        with ARQ_LOG.open("rb") as arq:
            arq.seek(0, os.SEEK_END)
            arq.seek(max(0, arq.tell() - 65536))
            linhas = arq.read().decode("utf-8", "replace").splitlines()
    except OSError:
        return False
    for linha in linhas:
        try:
            d = json.loads(linha)
        except ValueError:
            continue
        if d.get("session_id") == session_id and d.get("skill") == skill:
            return True
    return False


def _abrir_log_privado(caminho: Path):
    """Abre o log para acréscimo com modo 600: ele cita pedidos e comandos do dono."""
    fd = os.open(caminho, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o600)
    if hasattr(os, "fchmod"):  # arquivo antigo, criado com 644 antes desta regra
        try:
            os.fchmod(fd, 0o600)
        except OSError:
            pass
    return os.fdopen(fd, "a", encoding="utf-8")


def registrar(config: dict, decisao: dict) -> None:
    """Linha de auditoria (nada lê o log para decidir); rotação sob trava (N8)."""
    try:
        armazem.acrescentar_jsonl(ARQ_LOG, decisao, max_bytes=config.get("log_max_bytes", 5242880))
    except OSError:
        pass


def texto_status(config: dict, decisao: dict | None, modo: str) -> str:
    aviso = ""
    if (RAIZ / ".claude" / "skills").exists() or (RAIZ / ".agents" / "skills").exists():
        aviso = "⚠ skills duplicadas · "
    if modo == "off":
        return aviso + "roteador: off"
    if decisao is None:
        return aviso + f"roteador: {modo}"
    if decisao.get("falha") == "chave_ausente":
        return aviso + "roteador: sem chave"
    skill = decisao.get("skill") or "—"
    chance = decisao.get("skill_chance")
    parte_skill = f"skill: {skill}" + (
        f" {chance:.2f}" if isinstance(chance, float) and decisao.get("skill") else ""
    )
    ms = decisao.get("jev_ms")
    sufixo = f" · {ms}ms" if ms else ""
    if decisao.get("atalho") == "comando":
        return aviso + f"roteador: comando /{decisao.get('comando')} · {parte_skill}"
    if decisao.get("atalho") == "direto":
        return aviso + "roteador: direto (>>)"
    if decisao.get("atalho") == "continuidade":
        rotulo = config["niveis"].get(decisao.get("nivel_final"), {}).get("rotulo", "?")
        return aviso + (
            f"roteador: retomada [continuidade] → {decisao.get('especialista')} ({rotulo}) · {parte_skill}"
        )
    if modo == "skills":
        prefixo = "seletor"
        if decisao.get("falha"):
            prefixo = "seletor: jev indisponível"
        return aviso + f"{prefixo} · {parte_skill}{sufixo}"
    nivel = decisao.get("nivel_final", "?")
    rotulo = config["niveis"].get(nivel, {}).get("rotulo", "?")
    if decisao.get("falha"):
        return aviso + f"roteador: jev indisponível → {rotulo.lower()} · {parte_skill}"
    conf = decisao.get("nivel_confianca")
    conf_txt = f" {conf:.2f}" if isinstance(conf, float) else ""
    escalada = decisao.get("escalada")
    seta = f" ↑{escalada}" if escalada else ""
    nome_nivel = {"dificil": "difícil"}.get(nivel, nivel)
    return (
        aviso
        + f"roteador: {nome_nivel}{conf_txt}{seta} → {decisao.get('especialista')} ({rotulo})"
        + f" · {parte_skill}{sufixo}"
    )


def gravar_status(texto: str) -> None:
    try:
        DIR_ESTADO.mkdir(parents=True, exist_ok=True)
        ARQ_STATUS.write_text(f"{_ROTULO_MAQUINA}{texto}\n", encoding="utf-8")
    except OSError:
        pass


# --------------------------------------------------------------- atalhos
_RE_ATALHO = re.compile(r"^\s*(#(?:rapido|padrao|profundo)|\$[a-z0-9][a-z0-9-]*)\s+", re.I)


def ler_atalhos(prompt: str, config: dict, skills: dict) -> tuple[str, str | None, str | None]:
    """Remove `#nivel` e `$skill` do início; devolve (texto, nivel, skill)."""
    por_atalho = {v["atalho"]: k for k, v in config["niveis"].items()}
    nivel = skill = None
    texto = prompt + " "
    for _ in range(2):
        m = _RE_ATALHO.match(texto)
        if not m:
            break
        token = m.group(1).lower()
        if token.startswith("#"):
            nivel = por_atalho.get(token[1:])
        elif token[1:] in skills:
            skill = token[1:]
        else:
            break
        texto = texto[m.end():]
    return texto.strip(), nivel, skill


# ------------------------------------------------------------------- Jev
def _criterios_choice(itens: dict, limite: int = 400) -> dict:
    return {nome: (desc or nome)[:limite] for nome, desc in itens.items()}


def montar_perguntas(
    cat: dict, elegiveis: dict, anterior: dict | None, abertas: list[dict] | None = None
) -> dict:
    perguntas = {
        "nivel": {
            "type": "choice",
            "instructions": (
                "How demanding is the software engineering request in `mensagem` for the "
                "project described in `projeto`? Judge the work needed, not the tone."
            ),
            "criteria": {
                "simples": {
                    "what": "Small, localized change or quick factual question",
                    "examples": [
                        "change a text, label or color",
                        "rename something",
                        "tweak one file",
                        "where is X defined?",
                    ],
                },
                "rotina": {
                    "what": "Common feature or task following existing patterns, in one layer",
                    "examples": [
                        "new Flutter screen",
                        "new handler or test following the existing pattern",
                        "write docs",
                    ],
                },
                "dificil": {
                    "what": "Hard, risky or cross-cutting work",
                    "examples": [
                        "bug with unknown cause",
                        "change spanning Rust, Python and Flutter",
                        ".proto contract change",
                        "database migration, RLS or multi-tenant isolation",
                        "concurrency, idempotency, debounce",
                        "security",
                        "deploy or VPS infrastructure",
                        "AI engine behavior",
                        "planning or architecture",
                    ],
                },
            },
        },
        "especialista": {
            "type": "choice",
            "instructions": (
                "Which specialist agent should do the work requested in `mensagem`?"
            ),
            "criteria": _criterios_choice(cat["especialistas"]),
        },
        "risco": {
            "type": "noul",
            "instructions": (
                "Could carrying out the request in `mensagem` break something that already "
                "works in the project?"
            ),
            "criteria": {
                "true": "The change touches working behavior, shared code, contracts, data or deploy",
                "false": "Read-only, isolated or purely additive work",
            },
        },
        "entregavel_texto": {
            "type": "noul",
            "instructions": (
                "Is the deliverable of `mensagem` a text for the user to read (analysis, plan, "
                "explanation, review report, prompt) rather than a change to code or files?"
            ),
            "criteria": {
                "true": "The user wants to read an answer or document",
                "false": "The user wants code, config or files changed",
            },
        },
    }
    if elegiveis:
        criterios = _criterios_choice(elegiveis)
        criterios["nenhuma"] = (
            "No listed skill applies: the request needs no specialized procedure"
        )
        perguntas["skill"] = {
            "type": "choice",
            "instructions": (
                "Which skill (a written procedure) should guide the work requested in "
                "`mensagem`? Pick a skill only when the user asks to carry out the activity "
                "that the skill describes. Answering a question, explaining a concept or "
                "making a small edit needs no skill: choose `nenhuma`."
            ),
            "criteria": criterios,
        }
    if abertas:
        # Fase 3: a continuação vira a escolha entre as tarefas abertas da sessão.
        criterios = {
            a["id"]: f"{a.get('titulo') or ''} — {(tarefas.ler(a['id']) or {}).get('pedido', '')[:300]}"
            for a in abertas
        }
        criterios["nova"] = "A new request, unrelated to the open tasks listed"
        perguntas["tarefa"] = {
            "type": "choice",
            "instructions": (
                "Which open task does `mensagem` continue or confirm (e.g. 'yes', 'go on', 'commit it', "
                "an adjustment to that task)? Choose `nova` when it starts a new, unrelated subject."
            ),
            "criteria": _criterios_choice(criterios),
        }
    if anterior:
        perguntas["continuacao"] = {
            "type": "noul",
            "instructions": (
                "Does `mensagem` continue or confirm the task in `tarefa_anterior` (e.g. 'yes', "
                "'go on', 'commit it', an adjustment to what was just done) instead of starting "
                "a new subject?"
            ),
            "criteria": {
                "true": "Follow-up, confirmation or adjustment of the previous task",
                "false": "A new, unrelated request",
            },
        }
    return perguntas


class FalhaJev(Exception):
    def __init__(self, motivo: str) -> None:
        super().__init__(motivo)
        self.motivo = motivo


def consultar_jev(config: dict, state: dict, perguntas: dict) -> tuple[dict, int]:
    """Uma requisição HTTP ao Jev. Imports de rede só aqui (partida rápida)."""
    import urllib.error
    import urllib.request

    chave = (os.environ.get("TYPESAFE_API_KEY") or "").strip()
    if not chave:
        raise FalhaJev("chave_ausente")
    corpo = json.dumps(
        {"model": config["jev"]["modelo"], "state": state, "questions": perguntas},
        ensure_ascii=False,
    ).encode("utf-8")
    req = urllib.request.Request(
        config["jev"]["url"],
        data=corpo,
        headers={"Authorization": f"Bearer {chave}", "Content-Type": "application/json"},
        method="POST",
    )
    inicio = time.perf_counter()
    try:
        with urllib.request.urlopen(req, timeout=config["jev"]["timeout_s"]) as resp:
            dados = json.load(resp)
    except urllib.error.HTTPError as exc:
        # Só o status: o corpo pode ecoar a mensagem.
        raise FalhaJev(f"http_{exc.code}") from None
    except TimeoutError:
        raise FalhaJev("timeout") from None
    except (urllib.error.URLError, OSError, ValueError) as exc:
        raise FalhaJev(f"rede_{type(exc).__name__}") from None
    return dados.get("answers", {}), int((time.perf_counter() - inicio) * 1000)


# --------------------------------------------------------------- decisão
_ORDEM = ["simples", "rotina", "dificil"]
# Confiança mínima do Jev em OUTRO especialista para trocar o herdado numa
# continuação (`limiares.troca_especialista_continuacao` sobrepõe).
TROCA_ESPECIALISTA_CONTINUACAO = 0.8


def versao_politica(config: dict) -> int:
    """`politica.versao` da configuração (1 = comportamento anterior ao plano 49)."""
    try:
        return int((config.get("politica") or {}).get("versao", 1))
    except (TypeError, ValueError):
        return 1


def _subir(nivel: str) -> str:
    return _ORDEM[min(_ORDEM.index(nivel) + 1, len(_ORDEM) - 1)]


def _resolver_par(config: dict, probs: dict, texto: str) -> tuple[str | None, bool]:
    """Desempate entre skills parecidas. Devolve (skill, aplicou_regra)."""
    ordenadas = sorted(
        ((k, v) for k, v in probs.items() if k != "nenhuma"), key=lambda kv: -kv[1]
    )
    if len(ordenadas) < 2:
        return None, False
    (a, pa), (b, pb) = ordenadas[0], ordenadas[1]
    lim = config["limiares"]["soma_par_concorrente_min"]
    for regra in config["pares_concorrentes"]:
        if {a, b} == set(regra["par"]) and pa + pb > lim:
            if tem_gatilho(texto, regra["gatilhos"]):
                return regra["especializada"], True
            return a, True
    return None, False


# Gatilho de até 3 letras (ex.: "pr") só casa como palavra inteira; os demais
# casam no início de uma palavra (prefixos como "refator", "vulnerab"). Antes o
# casamento era por substring e "pr" casava com "prod" e "problema".
TAMANHO_GATILHO_CURTO = 3


def tem_gatilho(texto: str, gatilhos: list[str]) -> bool:
    baixo = texto.lower()
    for gatilho in gatilhos:
        g = gatilho.strip().lower()
        if not g:
            continue
        fim = r"(?!\w)" if len(g) <= TAMANHO_GATILHO_CURTO else ""
        if re.search(rf"(?<!\w){re.escape(g)}{fim}", baixo):
            return True
    return False


def decidir(
    config: dict,
    respostas: dict,
    *,
    texto: str,
    anterior: dict | None,
    nivel_forcado: str | None = None,
    skill_forcada: str | None = None,
    fase_skill: str | None = None,
) -> dict:
    """Política explícita: respostas do Jev → nível, modelo, especialista, skill."""
    lim = config["limiares"]
    d: dict = {}

    # Continuação herda a tarefa anterior.
    cont = respostas.get("continuacao", {}).get("noul")
    d["continuacao"] = cont
    herda = anterior is not None and isinstance(cont, (int, float)) and cont > lim["continuacao_herda"]
    d["retomar"] = bool(herda)

    # Nível.
    r_nivel = respostas.get("nivel", {})
    d["nivel_jev"] = r_nivel.get("choice")
    d["nivel_confianca"] = r_nivel.get("confidence")
    d["risco"] = respostas.get("risco", {}).get("noul")
    escalada = None
    if nivel_forcado:
        nivel = nivel_forcado
        escalada = "manual"
    else:
        nivel = r_nivel.get("choice") if r_nivel.get("choice") in _ORDEM else "rotina"
        risco = d["risco"] or 0.0
        conf = r_nivel.get("confidence")
        v2 = versao_politica(config) >= 2
        # Sobe no máximo um nível; só registra a escalada se mudou algo.
        motivo_sobe = None
        if risco > lim["risco_sobe_nivel"]:
            motivo_sobe = "risco"
        elif (
            isinstance(conf, (int, float))
            and conf < lim["confianca_nivel_min"]
            # v2: a confiança baixa só leva `simples` a `rotina`. O sinal nunca foi
            # validado contra uma linha de base de dificuldade (defeito 4).
            and (not v2 or nivel == "simples")
        ):
            motivo_sobe = "confianca"
        if motivo_sobe and _subir(nivel) != nivel:
            nivel, escalada = _subir(nivel), motivo_sobe
        # v2: confirmação curta e segura ("pode commitar") desce mesmo na continuação.
        desce = (
            v2
            and r_nivel.get("choice") == "simples"
            and isinstance(conf, (int, float))
            and conf >= lim.get("desce_continuacao_confianca", 0.8)
            and risco < lim.get("desce_continuacao_risco", 0.3)
        )
        if herda and anterior.get("nivel_final") in _ORDEM and not desce:
            if _ORDEM.index(anterior["nivel_final"]) > _ORDEM.index(nivel):
                nivel, escalada = anterior["nivel_final"], "continuacao"
    d["nivel_final"] = nivel
    d["escalada"] = escalada
    d["modelo"] = config["niveis"][nivel]["modelo"]

    # Skill.
    r_skill = respostas.get("skill", {})
    probs = r_skill.get("probabilities") or {}
    ordenadas = sorted(probs.items(), key=lambda kv: -kv[1])
    d["skill_candidata"] = r_skill.get("choice")
    d["skill_chance"] = probs.get(r_skill.get("choice")) if r_skill else None
    d["skill_confianca"] = r_skill.get("confidence")
    if len(ordenadas) > 1:
        d["skill_segunda"], d["skill_segunda_chance"] = ordenadas[1]
    skill, motivo = None, None
    if skill_forcada:
        skill, motivo = skill_forcada, "manual"
    elif fase_skill:
        skill, motivo = fase_skill, "fase"
    else:
        # Skill nova aceita pelo Jev vence a herdada (ex.: "pode commitar" no
        # meio de uma investigação → commit-message); sem ela, herda.
        escolha = r_skill.get("choice")
        chance = d["skill_chance"] or 0.0
        conf = r_skill.get("confidence") or 0.0
        if (
            escolha
            and escolha != "nenhuma"
            and chance > lim["chance_skill_min"]
            and conf >= lim["confianca_skill_min"]
        ):
            skill, motivo = escolha, "jev"
        else:
            par, aplicou = _resolver_par(config, probs, texto)
            if aplicou:
                skill, motivo = par, "par"
            elif herda and anterior.get("skill"):
                skill, motivo = anterior["skill"], "continuacao"
    d["skill"] = skill
    d["skill_motivo"] = motivo

    # Especialista.
    r_esp = respostas.get("especialista", {})
    d["especialista_jev"] = r_esp.get("choice")
    d["especialista_confianca"] = r_esp.get("confidence")
    escolha_esp = r_esp.get("choice")
    conf_esp = r_esp.get("confidence") or 0.0
    troca_min = lim.get("troca_especialista_continuacao", TROCA_ESPECIALISTA_CONTINUACAO)
    if (
        herda
        and anterior.get("especialista")
        and not (escolha_esp and escolha_esp != anterior["especialista"] and conf_esp >= troca_min)
    ):
        # Continuação herda o especialista, salvo pedido claro de troca (Jev confiante em outro).
        esp, motivo_esp = anterior["especialista"], "continuacao"
    elif escolha_esp and conf_esp >= lim["confianca_especialista_min"]:
        esp, motivo_esp = escolha_esp, "jev"
    else:
        esp, motivo_esp = "general-purpose", "fallback"
    # A skill escolhida leva o especialista dela quando o Jev não indicou um específico.
    if esp == "general-purpose" and skill and skill in config["skill_para_especialista"]:
        esp, motivo_esp = config["skill_para_especialista"][skill], "skill"
    d["especialista"] = esp
    d["especialista_motivo"] = motivo_esp
    return d


def decisao_de_falha(config: dict, motivo: str, skill_forcada: str | None, fase_skill: str | None) -> dict:
    nivel = config.get("nivel_em_falha", "rotina")
    skill = skill_forcada or fase_skill
    return {
        "falha": motivo,
        "nivel_final": nivel,
        "modelo": config["niveis"][nivel]["modelo"],
        "especialista": "general-purpose",
        "skill": skill,
        "skill_motivo": ("manual" if skill_forcada else "fase") if skill else "falha",
        "retomar": False,
    }


# ------------------------------------------------------------- contexto
# Regra fixa do dono, injetada em toda mensagem dos modos `on` e `skills` (na
# sessão local e na do servidor). Não muda a decisão do roteador: só o
# comportamento esperado de quem executa.
REGRA_AUTONOMIA = (
    "[regra do dono] Autonomia e conclusão: não faça perguntas de decisão ao usuário. "
    "Diante de dúvida técnica, dispare um subagente de pesquisa (general-purpose), adote a "
    "opção mais robusta e profissional e registre o motivo em uma linha. Se um subagente "
    "devolver pergunta, resolva-a com outro subagente de pesquisa em vez de repassá-la. "
    "Ao receber planejamento ou tarefa, só conclua depois de executar tudo, conferir o "
    "resultado e fazer um review (skill `.context/skills/code-review/SKILL.md`, não a "
    "`/code-review` nativa) do que mudou, corrigindo os achados verificados. Continuam valendo as proibições vigentes: não disparar deploy de produção "
    "nem aprovar o environment `prod`, não apagar dados de produção, não contratar recurso pago."
)

# Papel da sessão principal no modo `on`. Sem esta regra, o texto só dizia
# "delegue", e a sessão principal respondia direto mensagens que julgava
# simples (pergunta curta, decisão sem skill, entregável que não é código).
# Vale só para a sessão principal: o subagente é quem executa, então a regra
# não deve ser repassada a ele (senão ele também se recusaria a executar).
# Não entra no modo `skills`, que por definição não delega: lá a própria
# sessão principal lê a skill e executa.
REGRA_COORDENADOR = (
    "[papel da sessão principal] Esta sessão é SÓ coordenadora: não responda, não pesquise, "
    "não leia nem edite arquivos e não execute comandos para atender à mensagem, nem quando ela "
    "parecer simples, não tiver skill ou pedir só texto. Toda interação, inclusive pergunta curta, "
    "vai a um subagente com o `model` indicado; aqui você só distribui, acompanha (SendMessage) e "
    "devolve o resultado. Pesquisar, executar, conferir e revisar, aqui, é exigir do subagente e "
    "checar o relatório. Este parágrafo é só desta sessão: não o repasse ao subagente."
)


# Partes fixas da delegação (modo `on`). Com `regras.no_inicio`, vão para o
# `SessionStart` junto com a regra do dono; a mensagem leva só o que muda.
REGRA_DELEGACAO = (
    "[delegação] Ao delegar: passe a mensagem do usuário LITERAL (sem os atalhos `#nivel`/`$skill`) "
    "e o contexto necessário (arquivos citados, decisões recentes e regras de memória relevantes: "
    "gitflow, sem testes na máquina local, comentários pt-br, commits sem auto-referência, e a regra "
    "do dono, de autonomia por pesquisa e conclusão só depois de conferir e revisar) e a linha "
    "`tarefa: T-…` da decisão, que o subagente usa em `execucao.py iniciar --tarefa T-…`. Skills citadas "
    "por uma skill ficam em `.context/skills/<slug>/SKILL.md`. Continuação: se já houver subagente da "
    "tarefa, continue com SendMessage em vez de abrir outro. Ao final: se o entregável for texto, "
    "entregue ao usuário o texto completo do subagente; se for código, responda com um resumo do que "
    "mudou, arquivos e pendências. Se um subagente opus não entregar após 2 cobranças, redespache no "
    "sonnet e avise. Se ele parar por limite de sessão da API, avise e retome com SendMessage depois."
)
REGRA_ENTREGA_INICIO = (
    "[entrega contínua] Quando a mensagem indicar a skill de entrega contínua, quem executa (no modo "
    "`on`, o subagente) segue o pipeline até o merge na dev e o relatório de aprovação para prod, sem "
    "paradas manuais, com o estado de cada passo em `python3 .claude/hooks/execucao.py`."
)
LEMBRETE_REGRAS = "[regras] As regras do início da sessão continuam valendo."


def regras_no_inicio(config: dict) -> bool:
    """`regras.no_inicio`: regras fixas no SessionStart e lembrete por mensagem (item 2.3)."""
    return bool((config.get("regras") or {}).get("no_inicio", False))


def texto_regras(config: dict) -> str:
    """Regra do dono: o arquivo `regras.arquivo` (relativo à configuração), senão a padrão."""
    nome = (config.get("regras") or {}).get("arquivo")
    if nome:
        try:
            texto = (ARQ_CONFIG.parent / nome).read_text(encoding="utf-8").strip()
            if texto:
                return texto
        except OSError:
            pass
    return REGRA_AUTONOMIA


def regras_de_inicio(config: dict, modo: str) -> str:
    """Bloco injetado no início da sessão (e depois de compactar), conforme o modo."""
    if modo == "off":
        return ""
    partes = ["[regras do projeto — início da sessão; valem para todas as mensagens]", texto_regras(config)]
    if modo == "on":
        partes.append(REGRA_DELEGACAO)
    partes.append(REGRA_ENTREGA_INICIO)
    return "\n".join(partes)


def regras_para_sessao(session_id: str | None, source: str | None = None) -> str:
    """Regras para o `SessionStart` (chamado pela continuidade); marca a sessão.

    Vazio no modo `off` ou com `regras.no_inicio` desligado (aí as regras seguem por
    mensagem, como antes).
    """
    config = carregar_config()
    modo = ler_modo(config)
    if not regras_no_inicio(config) or modo == "off":
        return ""
    texto = regras_de_inicio(config, modo)
    agora_iso = datetime.now(timezone.utc).isoformat(timespec="seconds")
    atualizar_sessao(
        session_id, lambda s: s.update(regras={"modo": modo, "em": agora_iso, "source": source})
    )
    return texto


def _regra(config: dict | None) -> str:
    """O que vai por mensagem no lugar da regra do dono."""
    return LEMBRETE_REGRAS if config is not None and regras_no_inicio(config) else REGRA_AUTONOMIA


def contexto_para_claude(modo: str, d: dict, ja_indicada: bool, config: dict | None = None) -> str:
    skill = d.get("skill")
    caminho = f".context/skills/{skill}/SKILL.md" if skill else None
    regra = _regra(config)
    if modo == "skills":
        if d.get("tarefa_id"):
            regra = f"[tarefa] {d['tarefa_id']} (use `--tarefa {d['tarefa_id']}` no `execucao.py iniciar`).\n{regra}"
        if not skill:
            return regra
        if ja_indicada:
            return (
                f"[seletor de skill] A skill `{skill}` já foi indicada nesta sessão; continue "
                f"seguindo-a.\n{regra}"
            )
        return (
            f"[seletor de skill] Skill indicada: `{skill}`. Leia e siga `{caminho}` antes de "
            "responder. Skills citadas por ela ficam em `.context/skills/<slug>/SKILL.md` "
            f"(ou via MCP dotcontext `skill getContent`).\n{regra}"
        )
    linhas = [
        "[roteador] Decisão para esta mensagem:",
        f"- nível: {d.get('nivel_final')} · modelo: {d.get('modelo')} · especialista: {d.get('especialista')}",
        f"- retomar: {'sim' if d.get('retomar') else 'não'} · entregável em texto: "
        f"{'sim' if d.get('entregavel_texto') else 'não'}"
        + (f" · tarefa: {d['tarefa_id']}" if d.get("tarefa_id") else ""),
        f"- skill: {skill or 'nenhuma'}",
    ]
    if d.get("falha"):
        linhas.append(f"- o Jev falhou ({d['falha']}); decisão de segurança aplicada.")
    # Vem antes da instrução de delegação para valer em toda decisão do modo
    # `on`, qualquer que seja nível, skill, entregável ou continuação.
    linhas.append(REGRA_COORDENADOR)
    if config is not None and regras_no_inicio(config):
        # As partes fixas da delegação estão no início da sessão (REGRA_DELEGACAO).
        linhas.append(
            f"Delegue a `{d.get('especialista')}` com `model: {d.get('modelo')}` (bloco [delegação] do início)."
        )
        if skill:
            linhas.append(f"O subagente lê e segue `{caminho}` antes de começar.")
        if d.get("retomar"):
            linhas.append("É continuação: prefira SendMessage ao subagente desta tarefa.")
        linhas.append(regra)
        return "\n".join(linhas)
    linhas.append(
        f"Delegue ao subagente `{d.get('especialista')}` com `model: {d.get('modelo')}`. Passe a "
        "mensagem do usuário LITERAL (sem os atalhos `#nivel`/`$skill`) e o contexto necessário "
        "(arquivos citados, decisões recentes e regras de memória relevantes: gitflow, sem testes "
        "na máquina local, comentários pt-br, commits sem auto-referência, e a regra do dono "
        "abaixo, de autonomia por pesquisa e conclusão só depois de conferir e revisar)."
    )
    if skill:
        linhas.append(
            f"Instrua o subagente a ler e seguir `{caminho}` antes de começar; skills citadas por "
            "ela ficam em `.context/skills/<slug>/SKILL.md`."
        )
    if d.get("tarefa_id"):
        linhas.append(
            f"Repasse ao subagente `tarefa: {d['tarefa_id']}` (ele usa em `execucao.py iniciar --tarefa`)."
        )
    if d.get("retomar"):
        linhas.append(
            "É continuação: se já houver subagente desta tarefa, continue com SendMessage em vez de abrir outro."
        )
    linhas.append(
        "Ao final: se o entregável for texto, entregue ao usuário o texto completo do subagente; se "
        "for código, responda com um resumo do que mudou, arquivos e pendências. Se um subagente opus "
        "não entregar após 2 cobranças, redespache no sonnet e avise. Se ele parar por limite de "
        "sessão da API, avise e retome com SendMessage depois."
    )
    linhas.append(REGRA_AUTONOMIA)
    return "\n".join(linhas)


# ------------------------------------------------------------- retomada
# Prefixo da instrução que o `continuidade.py` manda ao retomar uma sessão parada
# por limite de uso (mesmo valor de `continuidade.MARCA`).
MARCA_CONTINUIDADE = "[continuidade]"

# Início do "prompt" que o Claude Code entrega sem ser pedido do usuário: retorno de
# subagente, notificação de tarefa e mensagem de outra sessão (o relatório de uma
# retomada em fork chega à sessão original assim). Usado também pelo `continuidade.py`.
PREFIXOS_RETORNO_INTERNO = (
    "<agent-message",
    "<task-notification",
    "[Subagent hand-back]",
    "<cross-session-message",
)

INSTRUCAO_RETOMADA = (
    "[retomada] Esta mensagem é a retomada automática depois de um limite de uso, não um "
    "pedido novo. Continue a tarefa da decisão acima: retome o subagente existente com "
    "SendMessage; se ele não responder, abra um novo com o mesmo especialista e modelo e passe "
    "o estado da execução. Antes de qualquer ação com efeito externo (push, merge, rerun, "
    "branch), rode `python3 .claude/hooks/execucao.py pendentes` e "
    "`python3 .claude/hooks/execucao.py verificar <slug>` (a partir de `smart-agent-config/`) e "
    "continue do próximo passo, sem refazer push, merge ou espera de deploy já concluídos."
)


def _nivel_do_modelo(config: dict, modelo: str | None) -> str | None:
    """Nível cujo modelo é `modelo` (ex.: "sonnet" → "rotina"); None se nenhum."""
    for nivel in _ORDEM:
        if modelo and config["niveis"].get(nivel, {}).get("modelo") == modelo:
            return nivel
    return None


def decisao_de_continuidade(
    config: dict, anterior: dict | None, despacho: dict | None = None, tarefa: dict | None = None
) -> dict:
    """Decisão da retomada, sem consultar o Jev.

    Ordem: o último despacho de subagente antes do limite (`limite.despacho`, o
    trabalho que parou), a decisão da tarefa gravada no limite (fase 3) e, sem
    nenhum dos dois, a última decisão roteada da sessão (defeito 1 do plano 49).
    """
    if tarefa is not None:
        da_tarefa = anterior_da_tarefa(tarefa)
        if da_tarefa.get("nivel_final") in _ORDEM or da_tarefa.get("especialista"):
            anterior = dict(anterior or {}, **{k: v for k, v in da_tarefa.items() if v})
        d = _decisao_de_continuidade(config, anterior, despacho)
        d["tarefa_id"] = tarefa["id"]
        d["tarefa_titulo"] = tarefa.get("titulo")
        d["subagentes"] = [
            {"agent_id": s.get("agent_id"), "agent_type": s.get("agent_type"), "estado": s.get("estado")}
            for s in (tarefa.get("subagentes") or [])[-5:]
            if s.get("agent_id")
        ]
        if d.get("herdou_de") != "despacho":
            d["herdou_de"] = "tarefa"
        return d
    return _decisao_de_continuidade(config, anterior, despacho)


def _decisao_de_continuidade(config: dict, anterior: dict | None, despacho: dict | None) -> dict:
    if despacho and despacho.get("subagent_type"):
        nivel = _nivel_do_modelo(config, despacho.get("model"))
        if nivel is None:
            nivel = anterior["nivel_final"] if anterior and anterior.get("nivel_final") in _ORDEM else (
                config.get("nivel_em_falha", "rotina")
            )
        return {
            "nivel_final": nivel,
            "modelo": config["niveis"][nivel]["modelo"],
            "especialista": despacho["subagent_type"],
            "skill": (anterior or {}).get("skill"),
            "skill_motivo": "continuidade" if (anterior or {}).get("skill") else None,
            "retomar": True,
            "entregavel_texto": (anterior or {}).get("entregavel_texto"),
            "herdou_de": "despacho",
            "despacho_agent_id": despacho.get("agent_id"),
        }
    if anterior and anterior.get("nivel_final") in _ORDEM:
        nivel = anterior["nivel_final"]
        return {
            "nivel_final": nivel,
            "modelo": config["niveis"][nivel]["modelo"],
            "especialista": anterior.get("especialista") or "general-purpose",
            "skill": anterior.get("skill"),
            "skill_motivo": "continuidade" if anterior.get("skill") else None,
            "retomar": True,
            "entregavel_texto": anterior.get("entregavel_texto"),
            "herdou_de": anterior.get("horario"),
        }
    nivel = config.get("nivel_em_falha", "rotina")
    return {
        "nivel_final": nivel,
        "modelo": config["niveis"][nivel]["modelo"],
        "especialista": "general-purpose",
        "skill": None,
        "skill_motivo": None,
        "retomar": True,
        "entregavel_texto": None,
        "herdou_de": None,
    }


def limite_da_continuidade(session_id: str, origem: str | None) -> dict:
    """`limite` gravado pela continuidade (despacho e tarefa que pararam), ou {}.

    Lê o JSON da continuidade sem importá-la (partida rápida); com `--fork-session`
    a sessão é nova e o limite está na original (`origem`).
    """
    try:
        estado = json.loads((caminhos.continuidade() / "estado.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    sessoes = estado.get("sessoes") if isinstance(estado, dict) else None
    if not isinstance(sessoes, dict):
        return {}
    for sid in (session_id, origem):
        s = sessoes.get(sid) if sid else None
        limite = s.get("limite") if isinstance(s, dict) else None
        if isinstance(limite, dict) and (limite.get("despacho") or limite.get("tarefa_id")):
            return limite
    return {}


def despacho_no_limite(session_id: str, origem: str | None) -> dict | None:
    """Despacho de subagente gravado no limite da sessão (compatibilidade com a fase 1)."""
    despacho = limite_da_continuidade(session_id, origem).get("despacho")
    return despacho if isinstance(despacho, dict) and despacho.get("subagent_type") else None


def linha_tarefa_retomada(d: dict) -> str:
    """Tarefa que parou e os subagentes dela, para a retomada continuar o trabalho certo."""
    if not d.get("tarefa_id"):
        return ""
    texto = f"[tarefa] A retomada é da tarefa {d['tarefa_id']}"
    if d.get("tarefa_titulo"):
        texto += f" ({d['tarefa_titulo']})"
    subagentes = d.get("subagentes") or []
    if subagentes:
        lista = ", ".join(f"`{s['agent_id']}` ({s.get('agent_type') or '?'})" for s in subagentes)
        if d.get("fork"):
            # Retomada em fork: os subagentes são da sessão original (SendMessage não os alcança).
            texto += f". Subagentes dela, na sessão original: {lista}; abra um novo com o mesmo especialista"
        else:
            texto += f". Subagentes dela: {lista}; retome-os com SendMessage pelo agent_id antes de abrir outro"
    return texto + "."


def contexto_de_continuidade(modo: str, d: dict, config: dict | None = None) -> str:
    tarefa = linha_tarefa_retomada(d)
    if modo == "on":
        partes_on = [contexto_para_claude("on", d, False, config), INSTRUCAO_RETOMADA]
        return "\n".join(partes_on + ([tarefa] if tarefa else []))
    partes = [tarefa] if tarefa else []
    if d.get("skill"):
        partes.append(
            f"[seletor de skill] Continue seguindo a skill `{d['skill']}` "
            f"(`.context/skills/{d['skill']}/SKILL.md`)."
        )
    partes += [INSTRUCAO_RETOMADA, _regra(config)]
    return "\n".join(partes)


# ------------------------------------------------------- entrega contínua
# Pipeline ponta a ponta (plano 41 §12): mudança de código vai do pedido ao merge
# na dev e ao relatório de aprovação para prod sem paradas manuais. A skill fica
# fora do Jev (prefixo `entrega-`): o roteador anexa o caminho dela quando o
# entregável é código (modo `on`) ou quando já há execução em andamento.
SKILL_ENTREGA = "entrega-continua"
LINHA_ENTREGA_CURTA = (
    f"[entrega contínua] Código: siga também `.context/skills/{SKILL_ENTREGA}/SKILL.md` "
    "(no modo `on`, repasse ao subagente)."
)
LINHA_ENTREGA_CONTINUA = (
    f"[entrega contínua] Mudança de código: quem executa (no modo `on`, o subagente: repasse esta "
    f"linha) segue também `.context/skills/{SKILL_ENTREGA}/SKILL.md` "
    "(pipeline até o merge na dev e o relatório de aprovação para prod, sem paradas manuais; "
    "estado de cada passo em `python3 .claude/hooks/execucao.py`)."
)


def execucao_em_andamento() -> bool:
    try:
        import execucao  # mesmo diretório; só biblioteca padrão

        return bool(execucao.ativas())
    except Exception:  # noqa: BLE001 - o gancho não pode falhar por causa disso
        return False


def anexar_entrega_continua(contexto: str, d: dict, registro: dict, config: dict | None = None) -> str:
    if not (DIR_SKILLS / SKILL_ENTREGA / "SKILL.md").exists():
        return contexto
    if d.get("entregavel_texto") is False or execucao_em_andamento():
        registro["entrega_continua"] = True
        linha = LINHA_ENTREGA_CURTA if config is not None and regras_no_inicio(config) else LINHA_ENTREGA_CONTINUA
        return f"{contexto}\n{linha}" if contexto else linha
    return contexto


# Stub de skill expandido (`gerar_stubs_skills.py`): o marcador só vale como
# comentário HTML no INÍCIO do prompt, depois de outros comentários (a marca de
# arquivo gerado vem antes). Citado no meio de um texto, o termo não desliga a
# decisão (defeito 8 do plano 49).
RE_STUB_SKILL = re.compile(
    r"\s*(?:<!--(?:(?!-->).)*-->\s*)*?<!--\s*stub-skill:([a-z0-9-]+)\s*-->", re.S
)


# ------------------------------------------------------------------ fluxo
def processar(entrada: dict, config: dict, *, seco: bool = False) -> tuple[dict, str]:
    """Decide para uma mensagem. Devolve (registro, additionalContext)."""
    modo = ler_modo(config)
    prompt = entrada.get("prompt") or ""
    session_id = entrada.get("session_id") or ""
    agora = datetime.now(timezone.utc)
    base = {
        "horario": agora.isoformat(timespec="seconds"),
        "session_id": session_id,
        "modo": modo,
        "mensagem": mascarar(prompt)[:200],
    }
    # Retorno de subagente ou notificação de tarefa: o Claude Code manda esse
    # texto como "prompt", mas não é pedido do usuário — nem chama o Jev, nem
    # conta como `anterior` para continuação (ver `ler_ultima_decisao`).
    texto_bruto = prompt.strip()
    if texto_bruto.startswith(PREFIXOS_RETORNO_INTERNO):
        return base | {"atalho": "retorno_interno"}, ""

    if modo == "off":
        return base | {"atalho": "off"}, ""

    texto = prompt.strip()
    corrente = tarefa_corrente(session_id)
    if texto.startswith(">>"):
        # `>>` e `/comando` não passam pelo Jev, mas não trocam a tarefa (defeito 7).
        return base | {"atalho": "direto", "tarefa_id": corrente}, ""
    if texto.startswith(MARCA_CONTINUIDADE):
        # Retomada automática (continuidade.py): não é pedido novo e não passa pelo
        # Jev. Herda da tarefa gravada no limite (com o subagente que parou) ou, sem
        # ela, da última decisão da sessão, sem limite de janela: um limite de uso
        # costuma durar horas. Com `--fork-session` a sessão é nova; a original vem
        # no ambiente.
        anterior = ler_ultima_decisao(session_id, so_roteadas=True) if session_id else None
        origem = os.environ.get("ROTEADOR_CONTINUIDADE_ORIGEM")
        if anterior is None and origem and origem != session_id:
            anterior = ler_ultima_decisao(origem, so_roteadas=True)
        limite = limite_da_continuidade(session_id, origem)
        despacho = limite.get("despacho") if isinstance(limite.get("despacho"), dict) else None
        tarefa = tarefas.ler(limite["tarefa_id"]) if tarefas.valido(limite.get("tarefa_id")) else None
        if tarefa is None and corrente:
            tarefa = tarefas.ler(corrente)
        d = decisao_de_continuidade(config, anterior, despacho, tarefa)
        if origem and origem != session_id:
            d["fork"] = True
        registro = base | {"atalho": "continuidade", "jev_ms": None} | d
        registro["injetado"] = ("delegacao+" if modo == "on" else "") + "retomada+regra"
        if tarefa is not None and not seco:
            tarefas.tocar(tarefa["id"], session_id, evento="retomada")
        contexto = anexar_entrega_continua(contexto_de_continuidade(modo, d, config), d, registro, config)
        return registro, _com_regras_se_faltam(config, modo, session_id, registro, contexto)
    cat = catalogo()
    marcador = RE_STUB_SKILL.match(texto)
    if texto.startswith("/") or marcador:
        nome = marcador.group(1) if marcador else texto[1:].split(maxsplit=1)[0] if len(texto) > 1 else ""
        skill = nome if nome in cat["skills"] else None
        return base | {"atalho": "comando", "comando": nome, "skill": skill, "tarefa_id": corrente,
                       "skill_motivo": "comando" if skill else None}, ""

    texto, tarefa_forcada = ler_atalho_tarefa(texto)
    texto, nivel_forcado, skill_forcada = ler_atalhos(texto, config, cat["skills"])
    atalho = "manual" if (nivel_forcado or skill_forcada or tarefa_forcada) else None

    fase = fase_ativa()
    fase_skill = config["fase_para_skill"].get(fase) if fase else None

    por_escolha = modo_tarefas(config) == "escolha"
    abertas = tarefas.abertas(session_id) if por_escolha and not tarefa_forcada else []
    anterior = None
    if not por_escolha:
        # Modo antigo (`tarefas.modo: "continuacao"`): sim/não contra a linha anterior.
        anterior = ler_ultima_decisao(session_id) if session_id else None
        if anterior:
            try:
                quando = datetime.fromisoformat(anterior["horario"])
                janela = timedelta(minutes=config.get("janela_tarefa_anterior_min", 120))
                if agora - quando > janela or anterior.get("atalho") in ("direto", "comando", "off"):
                    anterior = None
            except (KeyError, ValueError):
                anterior = None

    elegiveis = skills_elegiveis(config, cat["skills"])
    if skill_forcada or fase_skill:
        elegiveis = {}
    state = {
        "mensagem": mascarar(texto)[:2000],
        "projeto": config["projeto"],
    }
    if anterior:
        state["tarefa_anterior"] = {
            "mensagem": anterior.get("mensagem", ""),
            "nivel": anterior.get("nivel_final"),
            "especialista": anterior.get("especialista"),
            "skill": anterior.get("skill"),
        }
    if abertas:
        state["tarefas_abertas"] = [{"id": a["id"], "titulo": a.get("titulo")} for a in abertas]
    perguntas = montar_perguntas(cat, elegiveis, anterior, abertas)
    if modo == "skills":
        # Sem delegação: só a skill (e a tarefa/continuação, para herdá-la).
        perguntas = {k: v for k, v in perguntas.items() if k in ("skill", "continuacao", "tarefa")}

    if not perguntas:
        respostas, jev_ms, falha = {}, None, None
    else:
        try:
            respostas, jev_ms = consultar_jev(config, state, perguntas)
            falha = None
        except FalhaJev as exc:
            respostas, jev_ms, falha = {}, None, exc.motivo

    # Tarefa da mensagem: atalho, escolha do Jev acima do limiar, ou nova.
    escolha = escolher_tarefa(config, respostas, abertas, tarefa_forcada, corrente if falha else None)
    if escolha["tarefa"] is not None and por_escolha:
        anterior = anterior_da_tarefa(escolha["tarefa"])
        # A escolha já passou do limiar: para a política, é continuação com a
        # confiança da escolha (o atalho conta como certeza).
        if isinstance(escolha.get("confianca"), (int, float)):
            respostas = dict(respostas, continuacao={"noul": float(escolha["confianca"])})

    if falha:
        d = decisao_de_falha(config, falha, skill_forcada, fase_skill)
    else:
        d = decidir(
            config,
            respostas,
            texto=texto,
            anterior=anterior,
            nivel_forcado=nivel_forcado,
            skill_forcada=skill_forcada,
            fase_skill=fase_skill,
        )
        d["entregavel_texto"] = respostas.get("entregavel_texto", {}).get("noul")
        if isinstance(d["entregavel_texto"], (int, float)):
            d["entregavel_texto"] = d["entregavel_texto"] > 0.5

    # Só no modo `skills` a instrução não se repete: no modo `on` cada
    # subagente começa do zero e precisa do caminho de novo.
    ja = (
        modo == "skills"
        and bool(d.get("skill"))
        and not seco
        and skill_ja_indicada(session_id, d["skill"])
    )
    if modo == "skills":
        # Sem pergunta de nível no modo `skills`: nível e especialista seriam fictícios (N6).
        for chave in CAMPOS_SO_DO_MODO_ON:
            d.pop(chave, None)
    if not por_escolha and escolha["tarefa"] is None and d.get("retomar") and corrente:
        escolha = {"tarefa": tarefas.ler(corrente), "motivo": "continuacao", "confianca": d.get("continuacao")}
    d.update(aplicar_tarefa(escolha, texto, session_id, d, seco))
    registro = base | {"atalho": atalho, "fase": fase, "jev_ms": jev_ms} | d
    registro["injetado"] = (
        "caminho" if d.get("skill") and not ja else "ja_indicada" if ja else "nada"
    ) + "+regra"
    contexto = contexto_para_claude(modo, d, ja, config)
    if modo == "on":
        registro["injetado"] = "delegacao+" + registro["injetado"]
    contexto = anexar_entrega_continua(contexto, d, registro, config)
    return registro, _com_regras_se_faltam(config, modo, session_id, registro, contexto)


# ----------------------------------------------------------- tarefas (fase 3)
_RE_ATALHO_TAREFA = re.compile(r"^\s*@(T-[A-Za-z0-9-]+)\b\s*")


def modo_tarefas(config: dict) -> str:
    """`tarefas.modo`: "escolha" (padrão, pergunta `tarefa`) ou "continuacao" (sim/não antigo)."""
    return (config.get("tarefas") or {}).get("modo", "escolha")


def tarefa_corrente(session_id: str | None) -> str | None:
    tid = (ler_sessao(session_id) or {}).get("tarefa_corrente") if session_id else None
    return tid if tarefas.valido(tid) else None


def ler_atalho_tarefa(texto: str) -> tuple[str, str | None]:
    """`@T-AAAAMMDD-NNNN` no início força a tarefa; devolve (texto sem o atalho, id)."""
    m = _RE_ATALHO_TAREFA.match(texto)
    if not m or not tarefas.valido(m.group(1)) or tarefas.ler(m.group(1)) is None:
        return texto, None
    return texto[m.end():].strip(), m.group(1)


def escolher_tarefa(config: dict, respostas: dict, abertas: list[dict], forcada: str | None,
                    em_falha: str | None) -> dict:
    """Tarefa desta mensagem: {tarefa (dict|None = nova), motivo, confianca}.

    Ordem (plano 49, 4.3): atalho `@T-…`; escolha do classificador entre as abertas
    com confiança ≥ `limiares.tarefa_min` (0,6); abaixo disso, nova. Se o
    classificador falhou, fica a tarefa corrente da sessão (não cria uma por falha).
    """
    if forcada:
        return {"tarefa": tarefas.ler(forcada), "motivo": "atalho", "confianca": 1.0}
    if em_falha:
        tarefa = tarefas.ler(em_falha)
        if tarefa is not None and tarefa.get("estado") not in tarefas.FINAIS:
            return {"tarefa": tarefa, "motivo": "falha", "confianca": None}
    r_tarefa = respostas.get("tarefa") or {}
    escolhida = r_tarefa.get("choice")
    conf = r_tarefa.get("confidence")
    minimo = config["limiares"].get("tarefa_min", 0.6)
    ids = {a["id"] for a in abertas}
    if escolhida in ids and isinstance(conf, (int, float)) and conf >= minimo:
        tarefa = tarefas.ler(escolhida)
        if tarefa is not None:
            return {"tarefa": tarefa, "motivo": "escolha", "confianca": conf}
    return {"tarefa": None, "motivo": "nova", "confianca": conf if escolhida == "nova" else None}


def anterior_da_tarefa(tarefa: dict) -> dict:
    """A decisão gravada na tarefa, no formato de `anterior` que a política espera."""
    dec = tarefa.get("decisao") or {}
    return {
        "nivel_final": dec.get("nivel"),
        "especialista": dec.get("especialista"),
        "skill": dec.get("skill"),
        "mensagem": tarefa.get("titulo") or "",
    }


def decisao_da_tarefa(d: dict) -> dict:
    """Resumo da decisão que fica na tarefa (seção 4.3 do plano 49)."""
    entregavel = d.get("entregavel_texto")
    return {k: v for k, v in {
        "nivel": d.get("nivel_final"), "modelo": d.get("modelo"), "especialista": d.get("especialista"),
        "skill": d.get("skill"),
        "entregavel": None if entregavel is None else ("texto" if entregavel else "codigo"),
    }.items() if v is not None}


def aplicar_tarefa(escolha: dict, texto: str, session_id: str, d: dict, seco: bool) -> dict:
    """Cria ou atualiza a tarefa da mensagem; devolve os campos `tarefa_*` do registro."""
    tarefa = escolha.get("tarefa")
    campos = {"tarefa_motivo": escolha.get("motivo"), "tarefa_confianca": escolha.get("confianca")}
    if seco:
        return campos | {"tarefa_id": tarefa["id"] if tarefa else None}
    try:
        if tarefa is not None:
            tarefas.tocar(tarefa["id"], session_id, decisao_da_tarefa(d))
            return campos | {"tarefa_id": tarefa["id"]}
        nova = tarefas.criar(texto, session_id or None, decisao_da_tarefa(d))
        return campos | {"tarefa_id": nova["id"], "tarefa_nova": True}
    except (OSError, TimeoutError, ValueError):
        # Sem tarefa por erro de disco: a decisão segue (o gancho não pode falhar por isso).
        return campos | {"tarefa_id": None, "tarefa_falha": True}


# Chaves que só existem quando o nível foi perguntado (modo `on`).
CAMPOS_SO_DO_MODO_ON = (
    "nivel_final", "modelo", "escalada", "nivel_jev", "nivel_confianca", "risco",
    "especialista", "especialista_motivo", "especialista_jev", "especialista_confianca",
)


def skills_elegiveis(config: dict, skills: dict) -> dict:
    """Skills que o classificador pode escolher (item 2.6 do plano 49).

    Saem as de prefixo em `skills_fora_do_jev_prefixos` e as listadas em
    `skills_fora_do_classificador`. `skills_com_stub` (ex-`skills_manuais`) só decide
    quais skills ganham comando; o Jev continua podendo escolhê-las.
    """
    prefixos = tuple(config.get("skills_fora_do_jev_prefixos", []))
    fora = set(config.get("skills_fora_do_classificador", []))
    return {s: desc for s, desc in skills.items() if not s.startswith(prefixos) and s not in fora}


def _com_regras_se_faltam(config: dict, modo: str, session_id: str, registro: dict, contexto: str) -> str:
    """Com `regras.no_inicio`, injeta o bloco de regras se esta sessão ainda não o tem no modo atual.

    Cobre a sessão aberta antes do gancho de `SessionStart` existir e a troca de modo
    no meio da sessão (o bloco do `on` tem a delegação; o do `skills`, não).
    """
    if not regras_no_inicio(config) or modo == "off" or not contexto:
        return contexto
    regras = (ler_sessao(session_id) or {}).get("regras") or {}
    if regras.get("modo") == modo:
        return contexto
    registro["regras_injetadas"] = True
    return regras_de_inicio(config, modo) + "\n" + contexto


def status_linha(entrada: dict) -> str:
    """Linha de status desta sessão (`statusLine`), com a da continuidade embaixo.

    O Claude Code manda ao `statusLine` um JSON com `session_id` no stdin. Sem
    sessão conhecida, cai no `status.txt` global (comportamento anterior).
    """
    sessao = ler_sessao(str(entrada.get("session_id") or ""))
    if sessao and sessao.get("status"):
        linha = f"{_ROTULO_MAQUINA}{sessao['status']}"
    else:
        try:
            linha = ARQ_STATUS.read_text(encoding="utf-8").rstrip("\n")
        except OSError:
            linha = "roteador: sem status"
    try:
        extra = (caminhos.continuidade() / "status.txt").read_text(encoding="utf-8").rstrip("\n")
    except OSError:
        extra = ""
    return linha + ("\n" + extra if extra else "")


def cli_tarefas(argv: list[str]) -> int:
    """`--cli tarefas [listar [--todas] | mostrar <id> | fechar <id> [--abandonar]]`."""
    acao = argv[0] if argv else "listar"
    if acao == "listar":
        itens = tarefas.listar(incluir_finais="--todas" in argv)
        print("\n".join(tarefas.linha(i) for i in itens) if itens else "nenhuma tarefa aberta")
        return 0
    if acao in ("mostrar", "fechar") and len(argv) > 1:
        tid = argv[1]
        if tarefas.ler(tid) is None:
            print(f"tarefa {tid} não existe", file=sys.stderr)
            return 1
        if acao == "fechar":
            estado = "abandonada" if "--abandonar" in argv else "concluida"
            tarefas.transicionar(tid, estado, f"fechada_{estado}")
        print(json.dumps(tarefas.ler(tid), ensure_ascii=False, indent=2))
        return 0
    print("uso: roteador.py --cli tarefas [listar [--todas] | mostrar <id> | fechar <id> [--abandonar]]",
          file=sys.stderr)
    return 2


def cli(argv: list[str]) -> int:
    sys.stdout.reconfigure(encoding="utf-8")
    config = carregar_config()
    acao = argv[0] if argv else "status"
    if acao == "status-linha":
        try:
            bruto = "" if sys.stdin is None or sys.stdin.isatty() else sys.stdin.read()
            entrada = json.loads(bruto) if bruto.strip() else {}
        except (OSError, ValueError):
            entrada = {}
        print(status_linha(entrada if isinstance(entrada, dict) else {}))
        return 0
    if acao == "tarefas":
        return cli_tarefas(argv[1:])
    if acao in MODOS:
        DIR_ESTADO.mkdir(parents=True, exist_ok=True)
        ARQ_MODO.write_text(acao + "\n", encoding="utf-8")
        gravar_status(texto_status(config, None, acao))
        print(f"roteador: modo {acao}")
        if acao == "on":
            print("Lembrete: ponha a sessão principal no Haiku com /model haiku.")
        return 0
    modo = ler_modo(config)
    ultima = ler_ultima_decisao()
    print(f"máquina: {MACHINE_PREFIX}")
    print(f"modo: {modo}")
    print("chave TYPESAFE_API_KEY: " + ("presente" if os.environ.get("TYPESAFE_API_KEY") else "AUSENTE"))
    print("última decisão: " + (texto_status(config, ultima, modo) if ultima else "nenhuma"))
    return 0


USO = (
    "uso: roteador.py --cli on|skills|off|status|status-linha|tarefas   "
    "(sem argumentos: gancho UserPromptSubmit, JSON no stdin)"
)


def _entrada_do_gancho() -> dict | None:
    """JSON do evento, ou None se não é uma chamada de gancho `UserPromptSubmit`.

    Rodado à mão (terminal, sem stdin) ou com outro evento, o script não pode
    consultar o Jev nem gravar decisão (defeito 5 do plano 49: linhas falsas com
    mensagem vazia no log).
    """
    try:
        if sys.stdin is None or sys.stdin.isatty():
            return None
        bruto = sys.stdin.buffer.read().decode("utf-8", "replace")
    except (OSError, ValueError):
        return None
    try:
        entrada = json.loads(bruto) if bruto.strip() else None
    except ValueError:
        return None
    if not isinstance(entrada, dict) or entrada.get("hook_event_name") != "UserPromptSubmit":
        return None
    return entrada


def main() -> int:
    if len(sys.argv) > 1 and sys.argv[1] == "--cli":
        return cli(sys.argv[2:])
    # O gancho nunca pode travar a mensagem: qualquer erro sai em silêncio.
    try:
        entrada = _entrada_do_gancho()
        if entrada is None:
            # stderr: no stdout de um gancho o texto viraria contexto.
            sys.stderr.write(USO + "\n")
            return 0
        config = carregar_config()
        registro, contexto = processar(entrada, config)
        registro["gancho_ms"] = int((time.perf_counter() - _INICIO) * 1000)
        registro["maquina"] = MACHINE_PREFIX
        registrar(config, registro)
        # Retorno de subagente/notificação não é decisão: a linha de status
        # continua mostrando a última decisão de verdade (antes virava "? → None").
        if registro.get("atalho") != "retorno_interno":
            status = texto_status(config, registro, registro.get("modo", "skills"))
            gravar_status(status)
            registrar_sessao(registro, status)
        if contexto:
            saida = {
                "hookSpecificOutput": {
                    "hookEventName": "UserPromptSubmit",
                    "additionalContext": contexto,
                }
            }
            sys.stdout.buffer.write(json.dumps(saida, ensure_ascii=False).encode("utf-8"))
    except Exception as exc:  # noqa: BLE001 - o gancho não pode derrubar a sessão
        try:
            gravar_status(f"roteador: erro interno ({type(exc).__name__})")
        except Exception:  # noqa: BLE001
            pass
    return 0


if __name__ == "__main__":
    sys.exit(main())
