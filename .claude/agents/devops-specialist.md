---
type: agent
name: Devops Specialist
description: Maintain CI, release packages and the plugin manifest
agentType: devops-specialist
phases: [E, C]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---

## Responsibilities

- Manter `.github/workflows/ci.yml` (formatação, clippy, testes em Linux e Windows, plugin, binários) e `release.yml` (pacotes por versão).
- Publicar versões pelo gitflow de `docs/gitflow.md` (tag `vX.Y.Z` no merge em `main`).
- Manter o manifesto do plugin (`.claude-plugin/`) válido no modo estrito.
- Gerenciar segredos: `.env` nunca versionado.

## Infra Alvo

- GitHub Actions (runners hospedados) para CI e release.
- Binários estáticos: Linux (`x86_64-unknown-linux-musl`) e Windows (`x86_64-pc-windows-msvc`), abaixo de 6 MB.
- Exemplos de unidades systemd em `ops/`.

## Quality Checks

- Segredos nunca no repositório nem nos artefatos.
- CI verde antes do merge; o binário não é versionado.
- Release só por tag `vX.Y.Z`, criada pelo dono.
