# roteador-claude

Roteador de modelo, seletor de skill e continuidade após limite de uso para o
Claude Code, extraído do monorepo Smart Core Assistant v2 (`smart-agent-config/.claude/`)
para ser desenvolvido sem misturar com ele.

## O que é

Um plugin do Claude Code cujo motor é um único binário em Rust (`rust/`). A cada
mensagem, uma chamada ao classificador (TypeSafe/Jev) decide nível, modelo,
especialista, skill e a tarefa (`T-AAAAMMDD-NNNN`); depois de um limite de uso, a
continuidade retoma a sessão no ponto certo.

Nenhuma parte do produto é Python: o plugin, os ganchos, a instalação, a troca dos
ganchos e as ferramentas de desenvolvimento são todos Rust.

| Caminho | Papel |
|---|---|
| `.claude-plugin/` | Manifesto (`userConfig.chave_classificador`, sensível) e marketplace de um plugin só |
| `hooks/hooks.json` | Todos os eventos chamam `${CLAUDE_PLUGIN_ROOT}/bin/roteador hook` |
| `bin/roteador` (`.exe` no Windows) | Binário do motor, copiado de `rust/target/release/` após o build. Não é versionado (`.gitignore`) |
| `rust/nucleo/` | Crate pura: política, máscara, tarefas, configuração v2, datas |
| `rust/cli/` | Binário `roteador`: `hook`, `politica`, `tarefa`, `modo`, `status-linha`, `mascarar`, `execucao`, `verificar`, `instalar`, `config migrar`, `biblioteca validar`, `biblioteca stubs`, `versao` |
| `rust/ferramentas/` | Binário `roteador-ferramentas` (só desenvolvimento): `corpus conferir|gravar`, `medir`, `troca --status|--reverter` |
| `commands/`, `skills/roteador-uso/` | `/roteador`, `/tarefas` e a skill de uso do coordenador |
| `modelos/` | `config.json` (esquema v2) e `regras.md` (template vazio, copiado pelo `instalar`) |
| `config/roteador.config.json` | Configuração do projeto de origem, lida pelas ferramentas de corpus e medição |
| `corpus/casos.json` | 100 casos sintéticos de contrato (política e ganchos), com a saída esperada |
| `corpus/catalogo/` | Biblioteca sintética de skills e agentes para os testes |
| `corpus/avaliar_casos.json` | Casos da calibração do classificador (ainda sem ferramenta em Rust) |
| `docs/` | Plano 49, checklist, decisões, migração do VPS e registros históricos |

A chave do classificador vem de `TYPESAFE_API_KEY` ou do `userConfig` do plugin
(cofre de credenciais do Claude Code). Nunca grave o valor em arquivo.

## Instalação

```bash
cd rust && cargo build --release && cd ..
mkdir -p bin && cp rust/target/release/roteador bin/roteador   # no Windows: roteador.exe
claude plugin marketplace add <repositório deste plugin>
claude plugin install roteador@roteador-claude --scope project
bin/roteador instalar --projeto . [--agendador systemd|cron|schtasks [--aplicar]]
```

Sem `bin/roteador`, os ganchos saem sem erro e avisam no stderr como gerar o binário.
A distribuição do binário por release (um artefato por plataforma) ainda não existe: o CI
gera os artefatos, mas nenhum job publica release. Até lá, o binário vem do build local.

O estado do projeto fica em `.claude/roteador/` (só `config.json` e `regras.md` vão
para o git) e o da continuidade em `~/.claude/roteador-continuidade/`. Depois de
`claude plugin update`, rode o `instalar --agendador` de novo: o timer grava o caminho
resolvido do plugin. Desligar: `/roteador off`.

Para desenvolver, sem o plugin instalado, aponte a raiz explicitamente com
`ROTEADOR_PLUGIN=<raiz do repositório>` (o `CLAUDE_PLUGIN_ROOT` do Claude Code tem
precedência quando existe).

## Verificação

```bash
cd rust
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace          # inclui corpus, biblioteca de skills e segundo projeto
cargo build --release

# Ferramentas (binário de release e medição de partida)
cargo run --release -p roteador-ferramentas -- corpus conferir --motor "$PWD/target/release/roteador"
cargo run --release -p roteador-ferramentas -- medir "$PWD/target/release/roteador"

# Plugin e manifesto
claude plugin validate --strict .
```

Kill switch (desliga gancho e verificador na hora): `touch ~/.claude/roteador-desligado`
ou `ROTEADOR_DESLIGADO=1`.

Troca dos ganchos do VPS (reversível): `roteador-ferramentas troca --status` mostra o
estado; `troca --reverter [<backup>]` desfaz a troca. A troca em si foi aplicada em
2026-12-24 e não é repetida por esta ferramenta.

## Estado atual

Versão 0.5.0 (não lançada). Para clonar e continuar em outra máquina:
`docs/CLONAR-E-CONTINUAR.md`. Progresso em `docs/checklist.md`, decisões em
`docs/decisoes.md` e mudanças em `CHANGELOG.md`.

- Motor, ganchos, instalação, troca e ferramentas em Rust. O Python foi removido nesta
  versão; a versão anterior (com Python) está no histórico do git.
- Pendente: publicação do binário por release (ver Instalação).
- VPS: a troca dos ganchos foi aplicada em 2026-12-24 (`docs/migracao-vps.md`). A
  continuidade e a linha de status do monorepo ainda chamam a versão Python da máquina
  e só passam para o binário depois da aprovação do M5.6.
- Licença: nenhuma enquanto o repositório for privado (decisão do dono, D62).

## Fluxo de trabalho

- Gitflow (detalhes em `docs/gitflow.md`): `main` recebe só versões com tag `vX.Y.Z`;
  `dev` é a integração e a branch padrão; `feature/*` sai da `dev` e volta com `--no-ff`;
  `release/*` e `hotfix/*` voltam para `main` e `dev`.
- Commits em pt-br (`feat:`, `fix:`, `docs:`, `chore:`), comentários em pt-br.
- Remoto `origin` em `github.com/pwlimaverde/roteador-claude` (privado). O CI
  (`.github/workflows/ci.yml`) roda nos pushes e PRs: formatação, clippy, testes,
  build de release, validação do plugin e binários para Linux (musl) e Windows.

## O que ficou de fora, de propósito

| Item | Motivo |
|---|---|
| `guardrails.py` e seus testes | Regras de produção do Smart Core (tag `vX.Y.Z`, `deploy-prod`, prod do compose). Não roteiam nada; são do monorepo |
| Vigia (`/usr/local/lib/smartcore-vigia/vigia.py`) | Serviço da máquina (VPS), não do roteador |
| `.claude/roteador/decisoes.jsonl`, `status.txt`, `modo`, `catalogo.json`, `execucao/` | Dados de execução e cache da máquina (ignorados pelo git) |
| `~/.claude/roteador-continuidade/` | Estado da máquina |
| Stubs gerados das skills (`.claude/commands/*.md`) | Saída do gerador (`biblioteca stubs`), específica do catálogo do monorepo |
| Calibração do classificador (`avaliar`) | Depende de rede e da chave; ainda não portada |

## Histórico

Extraído em 2026-12-24 a pedido do dono, para desenvolver o plano 49 fora do
monorepo. Os pontos que prendiam o código ao layout do monorepo (caminhos de skills,
pipeline do Smart Core, textos com `.claude/hooks/execucao.py`) foram resolvidos na
versão 0.5.0 e não existem mais no código. A lista detalhada, com linhas da versão
anterior, está no histórico do git.
