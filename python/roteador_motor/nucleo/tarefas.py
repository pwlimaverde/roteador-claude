"""Máquina de estados da tarefa e escolha da tarefa de cada mensagem (plano 49, 4.3).

Puro: recebe datas e respostas prontas, não lê arquivo nem relógio.
"""

from __future__ import annotations

import re
from datetime import datetime, timedelta

from .mascarar import mascarar

ESTADOS = ("aberta", "em_andamento", "aguardando_dono", "pausada_limite", "concluida", "abandonada")
FINAIS = ("concluida", "abandonada")
RE_ID = re.compile(r"T-(?:\d{8}-\d{4,}|migr-[a-z0-9][a-z0-9-]{0,79})")
# Tarefa em andamento sem atividade por este tempo volta a `aberta` (não some).
DIAS_PARA_ABRIR = 7
LIMITE_TITULO = 80
LIMIAR_ESCOLHA = 0.6

# Transições permitidas (além de ficar no mesmo estado). Um estado final só sai
# por ação do dono (reabrir com uma mensagem, ou trocar concluída ↔ abandonada).
TRANSICOES = {
    "aberta": {"em_andamento", "aguardando_dono", "pausada_limite", "concluida", "abandonada"},
    "em_andamento": {"aberta", "aguardando_dono", "pausada_limite", "concluida", "abandonada"},
    "aguardando_dono": {"aberta", "em_andamento", "pausada_limite", "concluida", "abandonada"},
    "pausada_limite": {"aberta", "em_andamento", "aguardando_dono", "concluida", "abandonada"},
    "concluida": {"em_andamento", "abandonada"},
    "abandonada": {"em_andamento", "concluida"},
}


def valido(tarefa_id: str | None) -> bool:
    return bool(tarefa_id) and bool(RE_ID.fullmatch(str(tarefa_id)))


def pode_transicionar(de: str | None, para: str) -> bool:
    if para not in ESTADOS:
        return False
    if de is None or de == para:
        return True
    return para in TRANSICOES.get(de, set())


def estado_efetivo(estado: str | None, atualizada_em: datetime | None, momento: datetime) -> str:
    """`em_andamento` parada há mais de `DIAS_PARA_ABRIR` dias aparece como `aberta`."""
    estado = estado or "aberta"
    if estado == "em_andamento" and atualizada_em and momento - atualizada_em > timedelta(days=DIAS_PARA_ABRIR):
        return "aberta"
    return estado


def titulo_de(pedido: str) -> str:
    """Primeira linha não vazia do pedido mascarado, cortada em 80 caracteres."""
    linha = next((x.strip() for x in mascarar(pedido or "").splitlines() if x.strip()), "")
    linha = re.sub(r"\s+", " ", linha)
    return linha if len(linha) <= LIMITE_TITULO else linha[: LIMITE_TITULO - 1] + "…"


def escolher(
    abertas: list[str],
    resposta: dict | None,
    *,
    limiar: float = LIMIAR_ESCOLHA,
    forcada: str | None = None,
    corrente_em_falha: str | None = None,
) -> tuple[str | None, str, float | None]:
    """Tarefa da mensagem: (id ou None = nova, motivo, confiança).

    Ordem: atalho `@T-…` (`forcada`); com o classificador em falha, a tarefa
    corrente (não cria uma por falha); a escolha do classificador entre as
    abertas com confiança ≥ `limiar`; senão, nova.
    """
    if forcada:
        return forcada, "atalho", 1.0
    if corrente_em_falha:
        return corrente_em_falha, "falha", None
    resposta = resposta or {}
    escolhida = resposta.get("choice")
    conf = resposta.get("confidence")
    if escolhida in abertas and isinstance(conf, (int, float)) and conf >= limiar:
        return escolhida, "escolha", float(conf)
    return None, "nova", (float(conf) if escolhida == "nova" and isinstance(conf, (int, float)) else None)
