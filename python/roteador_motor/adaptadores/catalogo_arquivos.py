"""Catálogo de skills e especialistas lido de arquivos (porta `Catalogo`).

Fontes (plano 49, 4.1), na ordem em que vencem um nome repetido:
- `dotcontext`: `<catalogo>/skills/*/SKILL.md` e `<catalogo>/agents/*.md` com
  `type: agent` no frontmatter (o `.context/` do dotcontext);
- `claude`: `<raiz>/.claude/skills/*/SKILL.md` e `<raiz>/.claude/agents/*.md`
  (projetos sem dotcontext; o agente só precisa de `name`).

Frontmatter YAML simples (`chave: valor`), sem dependências.
"""

from __future__ import annotations

from pathlib import Path

GENERAL_PURPOSE = "Generic agent for research and multi-step tasks that fit no specialist"
FONTES_CONHECIDAS = ("dotcontext", "claude")


def frontmatter(caminho: Path) -> dict:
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


class CatalogoArquivos:
    """Junta as fontes pedidas; a primeira fonte vence um nome repetido."""

    def __init__(self, fontes: list[str], dir_catalogo: Path, raiz: Path):
        self.fontes = [f for f in fontes if f in FONTES_CONHECIDAS] or ["dotcontext"]
        self.dir_catalogo = dir_catalogo
        self.raiz = raiz

    def _pastas(self, fonte: str) -> tuple[Path, Path, bool]:
        """(pasta de skills, pasta de agentes, exige `type: agent`)."""
        if fonte == "claude":
            return self.raiz / ".claude" / "skills", self.raiz / ".claude" / "agents", False
        return self.dir_catalogo / "skills", self.dir_catalogo / "agents", True

    def arquivos(self) -> list[Path]:
        lista: list[Path] = []
        for fonte in self.fontes:
            skills, agentes, _ = self._pastas(fonte)
            lista += sorted(skills.glob("*/SKILL.md")) + sorted(agentes.glob("*.md"))
        return lista

    def assinatura(self) -> float:
        """Maior mtime dos arquivos e das pastas de skills (uma skill removida muda a pasta)."""
        valores = []
        for caminho in self.arquivos():
            try:
                valores.append(caminho.stat().st_mtime)
            except OSError:
                continue
        for fonte in self.fontes:
            pasta = self._pastas(fonte)[0]
            if pasta.exists():
                valores.append(pasta.stat().st_mtime)
        return max(valores, default=0.0)

    def skills(self) -> dict[str, str]:
        saida: dict[str, str] = {}
        for fonte in self.fontes:
            pasta = self._pastas(fonte)[0]
            for caminho in sorted(pasta.glob("*/SKILL.md")):
                meta = frontmatter(caminho)
                if meta.get("description"):
                    saida.setdefault(caminho.parent.name, meta["description"])
        return saida

    def especialistas(self) -> dict[str, str]:
        saida: dict[str, str] = {}
        for fonte in self.fontes:
            _, pasta, exige_tipo = self._pastas(fonte)
            for caminho in sorted(pasta.glob("*.md")):
                meta = frontmatter(caminho)
                if exige_tipo and meta.get("type") != "agent":
                    continue
                if meta.get("name"):
                    saida.setdefault(meta["name"], meta.get("description", ""))
        saida["general-purpose"] = GENERAL_PURPOSE
        return saida
