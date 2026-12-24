"""Configuração do roteador: esquema v2, migração v1 → v2 e visão interna (plano 49, 5.3).

Puro: recebe e devolve dicionários. Quem lê e grava o arquivo (com o backup
`.v1.bak`) é a aplicação.

- **v1** é o `roteador.config.json` de antes do plano 49: chaves soltas (`jev`,
  `fase_para_skill`, `skills_com_stub`...).
- **v2** agrupa por assunto (`classificador`, `catalogo`, `regras`, `extensoes`)
  e tira do arquivo versionado o ID do modelo do classificador (variável
  `ROTEADOR_JEV_MODELO`, com padrão no adaptador).
- **Visão interna** (`normalizar`) é o formato que a aplicação lê hoje: as chaves
  da v1 mais `catalogo`, `extensoes` e `classificador` já preenchidos. Assim o
  código de decisão não muda com o esquema.
"""

from __future__ import annotations

import copy

VERSAO_ATUAL = 2
EXTENSOES = ("prevc", "execucao", "entrega_continua", "regras_projeto")
SKILL_ENTREGA = "entrega-continua"

# Chaves que passam da v1 para a v2 sem mudar de nome nem de forma.
_DIRETAS = (
    "modo_padrao", "projeto", "niveis", "nivel_em_falha", "limiares", "politica", "tarefas",
    "janela_tarefa_anterior_min", "log_max_bytes", "skill_para_especialista", "pares_concorrentes",
    "continuidade",
)


class ConfigInvalida(ValueError):
    """Configuração sem uma chave obrigatória ou com versão desconhecida."""


def versao(config: dict) -> int:
    try:
        return int(config.get("versao", 1))
    except (TypeError, ValueError):
        return 1


def migrar_v1_para_v2(v1: dict) -> dict:
    """Converte a v1 para a v2 sem perder informação (a volta é `normalizar`)."""
    if versao(v1) >= 2:
        return copy.deepcopy(v1)
    v1 = copy.deepcopy(v1)
    v2: dict = {"versao": VERSAO_ATUAL}
    for chave in _DIRETAS:
        if chave in v1:
            v2[chave] = v1.pop(chave)
    jev = v1.pop("jev", {}) or {}
    v2["classificador"] = {
        "tipo": "jev",
        "url": jev.get("url", "https://api.typesafe.ai/v1/systemone"),
        "modelo_env": "ROTEADOR_JEV_MODELO",
        "timeout_s": jev.get("timeout_s", 4.0),
        "chave_env": "TYPESAFE_API_KEY",
    }
    if jev.get("modelo"):
        # Mantido para a migração não mudar o comportamento; a variável vence.
        v2["classificador"]["modelo"] = jev["modelo"]
    v2["catalogo"] = {
        "fontes": ["dotcontext"],
        "fora_do_classificador": v1.pop("skills_fora_do_classificador", []),
        "fora_do_classificador_prefixos": v1.pop("skills_fora_do_jev_prefixos", []),
        "com_stub": v1.pop("skills_com_stub", []),
    }
    regras = dict(v1.pop("regras", {}) or {})
    regras.setdefault("arquivo", None)
    regras.setdefault("no_inicio", False)
    regras.setdefault("lembrete_por_mensagem", True)
    v2["regras"] = regras
    v2["extensoes"] = {
        "prevc": {"ativa": True, "fase_para_skill": v1.pop("fase_para_skill", {})},
        "execucao": {"ativa": True},
        "entrega_continua": {"ativa": True, "skill": SKILL_ENTREGA},
        "regras_projeto": {"ativa": True},
    }
    # O que sobrar (chave desconhecida) fica onde estava, para não sumir.
    for chave, valor in v1.items():
        v2.setdefault(chave, valor)
    return v2


def normalizar(config: dict) -> dict:
    """Visão interna a partir da v1 ou da v2 (ver o cabeçalho)."""
    n = versao(config)
    if n > VERSAO_ATUAL:
        raise ConfigInvalida(f"versão de configuração desconhecida: {n}")
    v2 = migrar_v1_para_v2(config) if n < 2 else copy.deepcopy(config)
    interna = {k: v for k, v in v2.items() if k not in ("versao",)}
    classificador = dict(v2.get("classificador") or {})
    classificador.setdefault("tipo", "jev")
    classificador.setdefault("url", "https://api.typesafe.ai/v1/systemone")
    classificador.setdefault("timeout_s", 4.0)
    classificador.setdefault("modelo_env", "ROTEADOR_JEV_MODELO")
    classificador.setdefault("chave_env", "TYPESAFE_API_KEY")
    interna["classificador"] = classificador
    interna["jev"] = {k: classificador[k] for k in ("url", "timeout_s") if k in classificador}
    if classificador.get("modelo"):
        interna["jev"]["modelo"] = classificador["modelo"]
    catalogo = dict(v2.get("catalogo") or {})
    catalogo.setdefault("fontes", ["dotcontext"])
    interna["catalogo"] = catalogo
    interna["skills_fora_do_classificador"] = list(catalogo.get("fora_do_classificador") or [])
    interna["skills_fora_do_jev_prefixos"] = list(catalogo.get("fora_do_classificador_prefixos") or [])
    interna["skills_com_stub"] = list(catalogo.get("com_stub") or [])
    extensoes = {nome: dict((v2.get("extensoes") or {}).get(nome) or {}) for nome in EXTENSOES}
    for nome, ext in extensoes.items():
        ext.setdefault("ativa", True)
    extensoes["entrega_continua"].setdefault("skill", SKILL_ENTREGA)
    interna["extensoes"] = extensoes
    interna["fase_para_skill"] = dict(extensoes["prevc"].get("fase_para_skill") or {})
    regras = dict(v2.get("regras") or {})
    regras.setdefault("arquivo", None)
    regras.setdefault("no_inicio", False)
    regras.setdefault("lembrete_por_mensagem", True)
    interna["regras"] = regras
    interna.setdefault("modo_padrao", "skills")
    interna.setdefault("nivel_em_falha", "rotina")
    interna.setdefault("skill_para_especialista", {})
    interna.setdefault("pares_concorrentes", [])
    interna.setdefault("politica", {"versao": 2})
    interna.setdefault("tarefas", {"modo": "escolha"})
    for chave in ("projeto", "niveis", "limiares"):
        if chave not in interna:
            raise ConfigInvalida(f"configuração sem a chave obrigatória `{chave}`")
    return interna


def extensao_ativa(config: dict, nome: str) -> bool:
    """Extensão ligada na visão interna (sem a chave `extensoes`, todas ligadas, como na v1)."""
    ext = (config.get("extensoes") or {}).get(nome)
    return True if ext is None else bool(ext.get("ativa", True))
