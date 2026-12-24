"""Identidade de tarefa (`T-AAAAMMDD-NNNN`): índice, estados e subagentes.

Plano 49, seção 4.3 e fase 3. Uma tarefa é o trabalho pedido pelo dono, que pode
atravessar várias mensagens, sessões (fork da retomada) e subagentes. O ID nasce
no roteador, o único ponto que vê toda mensagem do dono; a continuidade e o
`execucao.py` só o recebem.

Em disco (pasta `tarefas/` do estado do projeto, ver `caminhos.py`):
- `indice.json`: contadores diários e um resumo por tarefa (id → título, estado,
  sessões, especialista, atualizada_em), para listar e escolher sem abrir cada arquivo;
- `<T-id>.json`: a tarefa completa.

Toda escrita passa pela trava `indice.lock` e grava de forma atômica. O pedido e
o título passam por `mascarar`. Só biblioteca padrão.
"""

from __future__ import annotations

import os
import re
import sys
from datetime import datetime, timedelta, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import armazem  # noqa: E402
import caminhos  # noqa: E402

DIR_TAREFAS = Path(os.getenv("ROTEADOR_TAREFAS_DIR") or (caminhos.estado() / "tarefas"))
ESTADOS = ("aberta", "em_andamento", "aguardando_dono", "pausada_limite", "concluida", "abandonada")
FINAIS = ("concluida", "abandonada")
RE_ID = re.compile(r"T-(?:\d{8}-\d{4,}|migr-[a-z0-9][a-z0-9-]{0,79})")
# Tarefa em andamento sem atividade por este tempo volta a `aberta` (não some).
DIAS_PARA_ABRIR = 7
LIMITE_PEDIDO = 2000
LIMITE_TITULO = 80
LIMITE_RESUMO_SUBAGENTE = 500


def _mascarar(texto: str) -> str:
    try:
        from roteador import mascarar
    except Exception:  # noqa: BLE001 - sem o roteador, máscara mínima
        return re.sub(r"\b[A-Za-z0-9_\-]{32,}\b", "<valor-longo>", texto)
    return mascarar(texto)


def agora() -> datetime:
    return datetime.now(timezone.utc)


def iso(dt: datetime) -> str:
    return dt.astimezone(timezone.utc).isoformat(timespec="seconds")


def de_iso(texto) -> datetime | None:
    try:
        dt = datetime.fromisoformat(str(texto))
    except (TypeError, ValueError):
        return None
    return dt if dt.tzinfo else dt.replace(tzinfo=timezone.utc)


def valido(tarefa_id: str | None) -> bool:
    return bool(tarefa_id) and bool(RE_ID.fullmatch(str(tarefa_id)))


def _arquivo(tarefa_id: str) -> Path:
    if not valido(tarefa_id):
        raise ValueError(f"id de tarefa inválido: {tarefa_id!r}")
    return DIR_TAREFAS / f"{tarefa_id}.json"


def _trava():
    return armazem.trava(DIR_TAREFAS / "indice.lock", espera_s=3)


def _ler_indice() -> dict:
    indice = armazem.ler_json(DIR_TAREFAS / "indice.json") or {}
    indice.setdefault("versao", 1)
    indice.setdefault("contadores", {})
    indice.setdefault("tarefas", {})
    return indice


def _gravar_indice(indice: dict) -> None:
    # Contadores de dias antigos não servem mais; guarda dois dias de folga para que
    # uma criação que esperou a trava na virada do dia não reuse um número.
    corte = (agora() - timedelta(days=2)).strftime("%Y%m%d")
    indice["contadores"] = {k: v for k, v in indice["contadores"].items() if k >= corte}
    armazem.gravar_json(DIR_TAREFAS / "indice.json", indice)


def _resumo(tarefa: dict) -> dict:
    return {
        "titulo": tarefa.get("titulo"),
        "estado": tarefa.get("estado"),
        "sessao": tarefa.get("sessao_origem"),
        "sessoes": list(tarefa.get("sessoes") or []),
        "especialista": (tarefa.get("decisao") or {}).get("especialista"),
        "atualizada_em": tarefa.get("atualizada_em"),
    }


def _gravar(indice: dict, tarefa: dict) -> None:
    armazem.gravar_json(_arquivo(tarefa["id"]), tarefa)
    indice["tarefas"][tarefa["id"]] = _resumo(tarefa)


def titulo_de(pedido: str) -> str:
    """Primeira linha do pedido mascarado, cortada em 80 caracteres."""
    linha = next((x.strip() for x in _mascarar(pedido or "").splitlines() if x.strip()), "")
    linha = re.sub(r"\s+", " ", linha)
    return linha if len(linha) <= LIMITE_TITULO else linha[: LIMITE_TITULO - 1] + "…"


def ler(tarefa_id: str) -> dict | None:
    try:
        return armazem.ler_json(_arquivo(tarefa_id))
    except ValueError:
        return None


def _evento(tarefa: dict, evento: str, **dados) -> None:
    tarefa.setdefault("historico", []).append({"em": iso(agora()), "evento": evento, **dados})
    tarefa["historico"] = tarefa["historico"][-50:]


def criar(pedido: str, sessao: str | None, decisao: dict | None = None, *, tarefa_id: str | None = None,
          estado: str = "em_andamento", execucao_slug: str | None = None) -> dict:
    """Cria a tarefa com o próximo ID do dia (ou `tarefa_id`, na migração)."""
    with _trava():
        momento = agora()  # dentro da trava: o dia do ID é o da gravação
        indice = _ler_indice()
        if tarefa_id is None:
            dia = momento.strftime("%Y%m%d")
            numero = int(indice["contadores"].get(dia, 0)) + 1
            indice["contadores"][dia] = numero
            tarefa_id = f"T-{dia}-{numero:04d}"
        elif not valido(tarefa_id):
            raise ValueError(f"id de tarefa inválido: {tarefa_id!r}")
        pedido_mascarado = _mascarar(pedido or "")[:LIMITE_PEDIDO]
        tarefa = {
            "id": tarefa_id,
            "titulo": titulo_de(pedido_mascarado),
            "pedido": pedido_mascarado,
            "estado": estado,
            "criada_em": iso(momento),
            "atualizada_em": iso(momento),
            "sessao_origem": sessao,
            "sessoes": [sessao] if sessao else [],
            "decisao": dict(decisao or {}),
            "subagentes": [],
            "execucao_slug": execucao_slug,
            "historico": [],
        }
        _evento(tarefa, "criada")
        _gravar(indice, tarefa)
        _gravar_indice(indice)
    return tarefa


def atualizar(tarefa_id: str, mudar) -> dict | None:
    """Lê a tarefa, aplica `mudar(tarefa)` e grava (índice junto), sob a trava."""
    with _trava():
        indice = _ler_indice()
        tarefa = ler(tarefa_id)
        if tarefa is None:
            return None
        mudar(tarefa)
        tarefa["atualizada_em"] = iso(agora())
        _gravar(indice, tarefa)
        _gravar_indice(indice)
    return tarefa


def transicionar(tarefa_id: str, estado: str, evento: str | None = None) -> dict | None:
    if estado not in ESTADOS:
        raise ValueError(f"estado de tarefa desconhecido: {estado}")

    def mudar(t: dict) -> None:
        if t.get("estado") != estado:
            _evento(t, evento or estado, de=t.get("estado"))
        t["estado"] = estado

    return atualizar(tarefa_id, mudar)


def tocar(tarefa_id: str, sessao: str | None, decisao: dict | None = None, evento: str = "mensagem") -> dict | None:
    """Mensagem do dono nesta tarefa: atividade, sessão, decisão mais recente e `em_andamento`."""

    def mudar(t: dict) -> None:
        if sessao and sessao not in t.setdefault("sessoes", []):
            t["sessoes"].append(sessao)
        if decisao:
            t["decisao"] = dict(decisao)
        if t.get("estado") != "em_andamento":
            _evento(t, "retomada" if t.get("estado") in ("pausada_limite", "aguardando_dono", "aberta") else evento,
                    de=t.get("estado"))
            t["estado"] = "em_andamento"

    return atualizar(tarefa_id, mudar)


def _efetivo(resumo: dict, momento: datetime) -> str:
    estado = resumo.get("estado") or "aberta"
    quando = de_iso(resumo.get("atualizada_em"))
    if estado == "em_andamento" and quando and momento - quando > timedelta(days=DIAS_PARA_ABRIR):
        return "aberta"
    return estado


def listar(*, sessao: str | None = None, incluir_finais: bool = False) -> list[dict]:
    """Resumos do índice (com `id`), do mais recente para o mais antigo.

    Uma tarefa `em_andamento` parada há mais de 7 dias aparece como `aberta`.
    """
    momento = agora()
    itens = []
    for tid, resumo in _ler_indice()["tarefas"].items():
        estado = _efetivo(resumo, momento)
        if not incluir_finais and estado in FINAIS:
            continue
        if sessao and sessao not in (resumo.get("sessoes") or []):
            continue
        itens.append(dict(resumo, id=tid, estado=estado))
    itens.sort(key=lambda x: str(x.get("atualizada_em") or ""), reverse=True)
    return itens


def abertas(sessao: str | None, limite: int = 5) -> list[dict]:
    """Até `limite` tarefas não finais da sessão, mais recentes primeiro."""
    return listar(sessao=sessao)[:limite] if sessao else []


def ligar_subagente(tarefa_id: str, agent_id: str | None, agent_type: str | None, *, modelo: str | None = None,
                    tool_use_id: str | None = None, estado: str | None = None) -> dict | None:
    """`PostToolUse` do Agent/Task: o subagente passa a fazer parte da tarefa."""

    def mudar(t: dict) -> None:
        subagentes = t.setdefault("subagentes", [])
        existente = next(
            (s for s in subagentes if (agent_id and s.get("agent_id") == agent_id)
             or (tool_use_id and s.get("tool_use_id") == tool_use_id)),
            None,
        )
        dados = {"agent_id": agent_id, "agent_type": agent_type, "tool_use_id": tool_use_id, "modelo": modelo,
                 "estado": estado, "em": iso(agora())}
        if existente is None:
            subagentes.append(dados)
            _evento(t, "subagente_ligado", agent_id=agent_id)
        else:
            existente.update({k: v for k, v in dados.items() if v is not None})
        t["subagentes"] = subagentes[-20:]

    return atualizar(tarefa_id, mudar)


def parar_subagente(tarefa_id: str, agent_id: str, resumo: str | None) -> bool:
    """`SubagentStop`: estado `completed` e os primeiros 500 caracteres da última mensagem."""
    achou = False

    def mudar(t: dict) -> None:
        nonlocal achou
        for s in t.get("subagentes") or []:
            if s.get("agent_id") == agent_id:
                s["estado"] = "completed"
                s["parado_em"] = iso(agora())
                if resumo:
                    s["resumo"] = _mascarar(resumo)[:LIMITE_RESUMO_SUBAGENTE]
                achou = True

    atualizar(tarefa_id, mudar)
    return achou


def tarefa_do_subagente(agent_id: str, sessao: str | None) -> str | None:
    """Tarefa da sessão que tem este subagente (as 20 mais recentes, finais incluídas)."""
    for resumo in listar(sessao=sessao, incluir_finais=True)[:20]:
        tarefa = ler(resumo["id"]) or {}
        if any(s.get("agent_id") == agent_id for s in tarefa.get("subagentes") or []):
            return resumo["id"]
    return None


def definir_execucao(tarefa_id: str, slug: str) -> dict | None:
    return atualizar(tarefa_id, lambda t: t.update(execucao_slug=slug))


def linha(resumo: dict, momento: datetime | None = None) -> str:
    """Uma linha do `/tarefas`: id, estado, especialista, há quanto tempo e título."""
    momento = momento or agora()
    quando = de_iso(resumo.get("atualizada_em"))
    if quando:
        minutos = int((momento - quando).total_seconds() // 60)
        idade = f"{minutos} min" if minutos < 60 else f"{minutos // 60} h" if minutos < 2880 else f"{minutos // 1440} d"
    else:
        idade = "?"
    return (f"{resumo.get('id')} · {resumo.get('estado')} · {resumo.get('especialista') or '—'} · há {idade} · "
            f"{resumo.get('titulo') or ''}")
