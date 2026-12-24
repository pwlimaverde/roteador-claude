"""Política explícita: respostas do classificador → nível, modelo, especialista, skill.

Puro (só `re`): a mesma entrada dá sempre a mesma decisão. É o contrato que o
motor em Rust reproduz caso a caso (paridade no corpus, plano 49 M5.1/M5.3).
"""

from __future__ import annotations

import re

ORDEM = ["simples", "rotina", "dificil"]
# Confiança mínima do Jev em OUTRO especialista para trocar o herdado numa
# continuação (`limiares.troca_especialista_continuacao` sobrepõe).
TROCA_ESPECIALISTA_CONTINUACAO = 0.8


def versao_politica(config: dict) -> int:
    """`politica.versao` da configuração (1 = comportamento anterior ao plano 49)."""
    try:
        return int((config.get("politica") or {}).get("versao", 1))
    except (TypeError, ValueError):
        return 1


def subir(nivel: str) -> str:
    return ORDEM[min(ORDEM.index(nivel) + 1, len(ORDEM) - 1)]


def resolver_par(config: dict, probs: dict, texto: str) -> tuple[str | None, bool]:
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
        nivel = r_nivel.get("choice") if r_nivel.get("choice") in ORDEM else "rotina"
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
        if motivo_sobe and subir(nivel) != nivel:
            nivel, escalada = subir(nivel), motivo_sobe
        # v2: confirmação curta e segura ("pode commitar") desce mesmo na continuação.
        desce = (
            v2
            and r_nivel.get("choice") == "simples"
            and isinstance(conf, (int, float))
            and conf >= lim.get("desce_continuacao_confianca", 0.8)
            and risco < lim.get("desce_continuacao_risco", 0.3)
        )
        if herda and anterior.get("nivel_final") in ORDEM and not desce:
            if ORDEM.index(anterior["nivel_final"]) > ORDEM.index(nivel):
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
            par, aplicou = resolver_par(config, probs, texto)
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


def nivel_do_modelo(config: dict, modelo: str | None) -> str | None:
    """Nível cujo modelo é `modelo` (ex.: "sonnet" → "rotina"); None se nenhum."""
    for nivel in ORDEM:
        if modelo and config["niveis"].get(nivel, {}).get("modelo") == modelo:
            return nivel
    return None
