# roteador-claude

Roteador de modelo, seletor de skill e continuidade após limite de uso para o
Claude Code, extraído do monorepo Smart Core Assistant v2
(`smart-agent-config/.claude/`) para ser desenvolvido sem misturar com ele.

## O que é

Um plugin do Claude Code (`.claude-plugin/`) com um ponto de entrada único em Python
só com biblioteca padrão e um motor em Rust (`rust/`) que já atende os comandos de
linha de comando e parte do gancho. A cada mensagem, uma chamada ao classificador (TypeSafe/Jev)
decide nível, modelo, especialista, skill e a tarefa (`T-AAAAMMDD-NNNN`); depois de um
limite de uso, a continuidade retoma a sessão no ponto certo.

| Caminho | Papel |
|---|---|
| `.claude-plugin/plugin.json`, `marketplace.json` | Manifesto do plugin (`userConfig.chave_classificador`, sensível) e marketplace de um plugin só |
| `hooks/hooks.json` | Todos os eventos apontam para `python/entrada.py hook` (`${CLAUDE_PLUGIN_ROOT}`) |
| `python/entrada.py` | Ponto de entrada único: `hook`, `tarefa`, `modo`, `status-linha`, `verificar`, `execucao`, `instalar`, `config migrar`, `politica`, `versao` |
| `python/instalar.py` | `roteador instalar`: prepara o projeto e o agendador da máquina |
| `python/roteador_motor/` | Pacote em camadas: `nucleo/` (puro), `portas/` (contratos), `adaptadores/` (arquivos, catálogo, classificadores, agendadores), `extensoes/` (`prevc`, `execucao`, `entrega_continua`, `regras_projeto`) |
| `hooks/*.py` | Aplicação em transição: `roteador.py`, `continuidade.py`, `execucao.py`, `tarefas.py` (usam o pacote; continuam executáveis no layout antigo) |
| `hooks/test_*.py` | Testes (unittest, sem rede, sem tocar no estado da máquina) |
| `commands/`, `skills/roteador-uso/` | `/roteador`, `/tarefas` e a skill de uso do coordenador |
| `modelos/` | `config.json` (esquema v2), `regras.md`, modelos da continuidade e `legado/` (forma antiga dos ganchos) |
| `config/roteador.config.json` | Configuração v1 do projeto de origem (referência e testes) |
| `corpus/casos.json` | 100 casos sintéticos de contrato (política e ganchos), com a saída esperada |
| `corpus/catalogo/` | Biblioteca sintética de skills e agentes para os testes |
| `rust/` | Motor em Rust: crate `nucleo` (puro: política, máscara, tarefas, configuração v2) e crate `cli` (binário `roteador`: `hook` inteiro, `politica`, `tarefa`, `modo`, `status-linha`, `mascarar`, `execucao`, `config migrar`, `versao`, `verificar` e `instalar` em Rust; nenhum comando delega ao Python) |
| `instalar/trocar-ganchos-vps.sh` | Troca reversível dos ganchos do VPS para o plugin (seco por padrão; aplicada no VPS em 2026-12-24) |
| `ferramentas/` | `corpus.py` (executor e paridade), `paridade_cli.py` (Python × Rust na CLI), `paridade_arquivos.py` (arquivos gravados pelo `hook`, byte a byte, e concorrência na mesma trava), `medir_partida.py`, `simular_segundo_projeto.sh`, `checar_camadas.py` |
| `docs/` | Plano 49, checklist, decisões, migração do VPS, plano de porte do `hook`, simulação do segundo projeto, notas das bibliotecas Rust |

A chave do classificador vem de `TYPESAFE_API_KEY` ou do `userConfig` do plugin
(cofre de credenciais do Claude Code). Nunca grave o valor em arquivo.

## Instalação

```bash
claude plugin marketplace add <repositório deste plugin>
claude plugin install roteador@roteador-claude --scope project
python3 python/entrada.py instalar --projeto . [--agendador systemd|cron|schtasks [--aplicar]]
```

O estado do projeto fica em `.claude/roteador/` (só `config.json` e `regras.md` vão
para o git) e o da continuidade em `~/.claude/roteador-continuidade/`. Depois de
`claude plugin update`, rode o `instalar --agendador` de novo: o timer grava o caminho
resolvido do plugin. Desligar: `/roteador off`.

## Verificação

```bash
python3 -I -m unittest discover -s hooks -p 'test_*.py'   # testes
python3 ferramentas/corpus.py conferir                     # corpus pelo ponto de entrada
python3 ferramentas/checar_camadas.py                      # regra de dependência
claude plugin validate --strict .                          # manifesto e marketplace
bash ferramentas/simular_segundo_projeto.sh                # instalação num projeto novo (temporário)

# Rust (em máquina compartilhada, com limites de memória e CPU)
cd rust && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
cargo build --release
python3 ferramentas/corpus.py conferir --motor rust/target/release/roteador   # com ROTEADOR_PYTHON_ENTRADA
python3 ferramentas/paridade_cli.py rust/target/release/roteador
python3 ferramentas/medir_partida.py rust/target/release/roteador --python
```

Kill switch (desliga gancho e verificador na hora): `touch ~/.claude/roteador-desligado`
ou `ROTEADOR_DESLIGADO=1`.

## Estado atual

Versão 0.5.0. Para clonar e continuar em outra máquina: `docs/CLONAR-E-CONTINUAR.md`.
Progresso em `docs/checklist.md`, decisões em `docs/decisoes.md` e
mudanças em `CHANGELOG.md`.

- Fases 1 a 4 do plano 49 em Python: feitas.
- Fase 5 (Rust): o `hook` inteiro roda em Rust, sem o Python (corpus 100/100, arquivos
  79/79, CLI 43/43); `hook UserPromptSubmit` com p50 de 5,9 ms contra 72 ms do Python.
  `verificar` e `instalar` também em Rust: nenhum comando delega ao Python
  (`docs/plano-porte-hook-rust.md`).
- Fase 6: segundo projeto simulado (`docs/simulacao-segundo-projeto.md`).
- VPS: troca dos ganchos aplicada em 2026-12-24 (`docs/migracao-vps.md`); as sessões da
  pasta `smart-agent-config` usam o plugin pelo `bin/roteador`, e o timer da
  continuidade segue no Python até o M5.6 (não aprovado; 2 semanas de observação).
- Licença: nenhuma enquanto o repositório for privado (decisão do dono, D62).

## Fluxo de trabalho

- Gitflow (detalhes em `docs/gitflow.md`): `main` recebe só versões com tag `vX.Y.Z`;
  `dev` é a integração e a branch padrão; `feature/*` sai da `dev` e volta com `--no-ff`;
  `release/*` e `hotfix/*` voltam para `main` e `dev`.
- Commits em pt-br (`feat:`, `fix:`, `docs:`, `chore:`), comentários em pt-br.
- Remoto `origin` em `github.com/pwlimaverde/roteador-claude` (privado); o CI
  (`.github/workflows/ci.yml`) roda nos pushes e PRs.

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

Pontos que prendiam o código ao layout do monorepo na extração (resolvidos nas fases 1 e 4 por `hooks/caminhos.py`, `python/entrada.py` e a configuração v2; mantidos como registro):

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
