"""Classificador TypeSafe/Jev por HTTP (porta `Classificador`).

Uma requisição por mensagem; imports de rede só na chamada (partida rápida).
A chave vem do ambiente (`chave_env`, padrão `TYPESAFE_API_KEY`) ou do
`userConfig` sensível do plugin (`CLAUDE_PLUGIN_OPTION_CHAVE_CLASSIFICADOR`);
nunca de arquivo. O ID do modelo vem de `ROTEADOR_JEV_MODELO`, da configuração
ou do padrão abaixo. Erro sai como código curto (`FalhaClassificador`), nunca o
corpo da resposta, que pode ecoar a mensagem.
"""

from __future__ import annotations

import json
import os
import time

from roteador_motor.portas import FalhaClassificador

MODELO_PADRAO = "jev-1.13.0"
VAR_CHAVE_PLUGIN = "CLAUDE_PLUGIN_OPTION_CHAVE_CLASSIFICADOR"


def chave(chave_env: str = "TYPESAFE_API_KEY") -> str:
    return (os.environ.get(chave_env) or os.environ.get(VAR_CHAVE_PLUGIN) or "").strip()


class ClassificadorJev:
    def __init__(self, config: dict):
        classificador = config.get("classificador") or {}
        jev = config.get("jev") or {}
        self.url = classificador.get("url") or jev.get("url") or "https://api.typesafe.ai/v1/systemone"
        self.timeout_s = float(classificador.get("timeout_s") or jev.get("timeout_s") or 4.0)
        modelo_env = classificador.get("modelo_env") or "ROTEADOR_JEV_MODELO"
        self.modelo = (
            (os.environ.get(modelo_env) or "").strip() or classificador.get("modelo") or jev.get("modelo")
            or MODELO_PADRAO
        )
        self.chave_env = classificador.get("chave_env") or "TYPESAFE_API_KEY"

    def classificar(self, estado: dict, perguntas: dict) -> tuple[dict, int]:
        import urllib.error
        import urllib.request

        segredo = chave(self.chave_env)
        if not segredo:
            raise FalhaClassificador("chave_ausente")
        corpo = json.dumps(
            {"model": self.modelo, "state": estado, "questions": perguntas}, ensure_ascii=False
        ).encode("utf-8")
        req = urllib.request.Request(
            self.url,
            data=corpo,
            headers={"Authorization": f"Bearer {segredo}", "Content-Type": "application/json"},
            method="POST",
        )
        inicio = time.perf_counter()
        try:
            with urllib.request.urlopen(req, timeout=self.timeout_s) as resp:
                dados = json.load(resp)
        except urllib.error.HTTPError as exc:
            raise FalhaClassificador(f"http_{exc.code}") from None
        except TimeoutError:
            raise FalhaClassificador("timeout") from None
        except (urllib.error.URLError, OSError, ValueError) as exc:
            raise FalhaClassificador(f"rede_{type(exc).__name__}") from None
        if not isinstance(dados, dict):
            raise FalhaClassificador("resposta_invalida")
        respostas = dados.get("answers", {})
        return (respostas if isinstance(respostas, dict) else {}), int((time.perf_counter() - inicio) * 1000)
