# roteador-claude

Roteador de modelo, seletor de skill e continuidade após limite de uso para o
Claude Code, extraído do monorepo Smart Core Assistant v2
(`smart-agent-config/.claude/`) para ser desenvolvido sem misturar com ele.

## O que é

Um conjunto de ganchos (hooks) do Claude Code, em Python só com biblioteca padrão:

| Arquivo | Papel |
|---|---|
| `hooks/roteador.py` | Gancho `UserPromptSubmit`: pergunta ao Jev (TypeSafe) nível, especialista e skill e injeta a decisão no contexto. Também `--cli on\|skills\|off\|status` |
| `hooks/continuidade.py` | Ganchos `SessionStart`, `Stop`, `StopFailure`, `Notification`, `CwdChanged`, `FileChanged` e o verificador do agendador: retoma a sessão depois de limite de uso |
| `hooks/execucao.py` | Estado da execução ponta a ponta (pedido → merge → deploy dev → relatório), usado pela retomada |
| `hooks/avaliar_roteador.py` + `avaliar_casos.json` | Calibração do roteador em modo seco |
| `hooks/validar_skills.py` | Valida a biblioteca de skills e a configuração do roteador |
| `hooks/gerar_stubs_skills.py` | Gera os stubs de `.claude/commands/` das skills manuais |
| `hooks/test_*.py` | Testes (unittest, sem rede) |
| `config/roteador.config.json` | Limiares, níveis, pares de skills, texto do projeto. Sem segredo |
| `commands/roteador.md` | Comando `/roteador` |
| `docs/planejamento/49-plano-roteador-modular.md` | Plano de evolução (fases 1 a 6) |
| `docs/tooling-roteador.md` | Trecho do `tooling.md` do monorepo sobre o roteador |
| `docs/ganchos-registrados.md` | Como os ganchos estão registrados hoje no VPS |
| `corpus/exemplos.jsonl` | 30 decisões reais anonimizadas (mensagem mascarada, sessão só como rótulo `s01`..`s30`, sem horário, modelo nem máquina) |

A chave do classificador vem da variável de ambiente `TYPESAFE_API_KEY`. Nunca
grave o valor em arquivo deste repositório.

## Estado atual

- **Cópia fiel** do monorepo na `dev` em `73f9037c` (2026-12-24); o plano 49 veio da
  cópia de trabalho, onde ainda não estava versionado. Nenhuma linha de código foi
  alterada.
- Os ganchos que rodam de verdade continuam sendo os do monorepo
  (`smart-agent-config/.claude/hooks/`). Este repositório ainda **não** está ligado a
  nenhum Claude Code.
- Os testes estão em `hooks/` junto do código porque importam os módulos pelo
  próprio diretório. **Ainda não rodam aqui sem ajuste**: o código procura a
  configuração em `<pai de hooks>/roteador.config.json` (aqui ela está em
  `config/`), a biblioteca de skills em `<raiz>/.context/` e o `settings.json` do
  projeto em `<pai de hooks>/settings.json`. Desacoplar esses caminhos é o primeiro
  trabalho da fase 1 (lista completa no histórico da extração, abaixo).

## Instalação (futuro)

O destino é um plugin do Claude Code (plano 49, seção 5.2):
`claude plugin marketplace add <repo>` e
`claude plugin install roteador@<marketplace> --scope project`, com o estado em
`.claude/roteador/` (projeto) e `${CLAUDE_PLUGIN_DATA}` (máquina). Na fase 5 o
motor vira um binário Rust `roteador`.

## Fluxo de trabalho

- `main`: linha estável. `dev`: desenvolvimento. Branches `feature/*` a partir da `dev`.
- Commits em pt-br (`feat:`, `fix:`, `docs:`, `chore:`), comentários em pt-br.
- Ainda sem remoto e sem CI.

## O que ficou de fora, de propósito

| Item | Motivo |
|---|---|
| `guardrails.py` e seus testes | Regras de produção do Smart Core (tag `vX.Y.Z`, `deploy-prod`, prod do compose). Não roteiam nada; são do monorepo |
| Vigia (`/usr/local/lib/smartcore-vigia/vigia.py`) | Serviço da máquina (VPS), não do roteador |
| `.claude/roteador/decisoes.jsonl`, `guardrails.jsonl`, `status.txt`, `modo`, `catalogo.json`, `execucao/` | Dados de execução e cache da máquina |
| `~/.claude/roteador-continuidade/` | Estado da máquina |
| Stubs gerados das skills (`.claude/commands/*.md`, exceto `roteador.md`) | Saída do gerador, específica do catálogo do monorepo |

## Histórico da extração

Extraído em 2026-12-24 a pedido do dono, para desenvolver o plano 49 fora do
monorepo. O plano previa começar em `smart-agent-config/ferramentas/roteador/` e
extrair só no segundo projeto (seção 5.1); a decisão do dono antecipou a extração.

Pontos que ainda prendem o código ao layout do monorepo (alvo da fase 1/4):

- `hooks/roteador.py:34-44`: `CLAUDE_DIR` = pai de `hooks/`; config, estado
  (`roteador/`), skills, agentes e `status.yaml` derivados dele e de `RAIZ`.
- `hooks/roteador.py:240`: procura cópias de skills em `.claude/skills` e `.agents/skills`.
- `hooks/roteador.py:643`, `:669`, `:680`, `:705`, `:741-742`, `:781`, `:795-797`, `:811`:
  textos e caminhos `.context/skills/...` e `.claude/hooks/execucao.py` (a partir de
  `smart-agent-config/`).
- `hooks/continuidade.py:47-50`: importa `roteador` do mesmo diretório.
- `hooks/continuidade.py:396`: `RAIZ_REPOSITORIO` = três níveis acima de `hooks/`.
- `hooks/continuidade.py:406`, `:523`: chama `execucao.py` do mesmo diretório.
- `hooks/execucao.py:49-51`: `RAIZ` e pasta de estado relativas a `hooks/`.
- `hooks/execucao.py:358-475`: pipeline fixo do Smart Core (`ci.yml`, `deploy-dev.yml`,
  `origin/dev`, tags `v*-beta.*`).
- `hooks/gerar_stubs_skills.py:20-23`, `:41-42`: `.claude/commands` e `.context/skills`.
- `hooks/validar_skills.py:105`, `:134-135`: cópias de skills em `.claude/skills` e `.agents/skills`; config e caminhos do roteador.
- `hooks/continuidade.py:1498-1521` (`--registrar-hooks`): grava os ganchos no `settings.json` do projeto/usuário; o texto de uso e os docstrings (`:25-31`) citam `.claude/`.
- Docstrings de uso em `hooks/*.py` e `hooks/test_*.py` (`python3 .claude/hooks/...`, "a partir de `smart-agent-config/`"): só texto, mas ficam desatualizados com a mudança de layout.
- `docs/ganchos-registrados.md` e `docs/tooling-roteador.md`: caminhos absolutos do VPS (`/opt/smartcore/...`, `/root/.claude/...`), registro histórico da máquina.
- `hooks/test_decidir_roteador.py:22`: lê `r.ARQ_CONFIG`.
- `hooks/test_continuidade_retomada.py:589`: lê o `settings.json` do projeto.
- `hooks/test_continuidade_*.py`: `RAIZ_REPOSITORIO / "smart-agent-config"`.
- `config/roteador.config.json`: `projeto`, `skill_para_especialista`,
  `pares_concorrentes` e `fase_para_skill` são do Smart Core (plano 49, seção 5.4).
- `commands/roteador.md`: chama `${CLAUDE_PROJECT_DIR}/.claude/hooks/roteador.py`.
