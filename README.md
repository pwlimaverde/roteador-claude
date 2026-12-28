# roteador-claude

Roteador de modelo, seletor de skill e continuidade após limite de uso para o
Claude Code, extraído do monorepo Smart Core Assistant v2 (`smart-agent-config/.claude/`)
para ser desenvolvido sem misturar com ele.

## O que é

Um plugin do Claude Code cujo motor é um único binário em Rust (`rust/`). A cada
mensagem, até duas chamadas ao classificador (TypeSafe/Jev) decidem nível, modelo,
especialista, skill e a tarefa (`T-AAAAMMDD-NNNN`); depois de um limite de uso, a
continuidade retoma a sessão no ponto certo.

| Caminho | Papel |
|---|---|
| `.claude-plugin/` | Manifesto e marketplace de um plugin só |
| `hooks/` | `hooks.json` registra os eventos; todos passam por `roteador.sh`, que confere se o binário roda e lhe entrega o evento. `compactar.mjs` é a única peça fora do Rust: a ponte, sem lógica, que o Claude Code exige para trocar as mensagens na compactação |
| `bin/roteador` (`.exe` no Windows) | Binário do motor, copiado de `rust/target/release/` após o build. Não é versionado (`.gitignore`) |
| `rust/nucleo/` | Crate pura: política, máscara, tarefas, configuração v2, datas |
| `rust/cli/` | Binário `roteador`: `hook`, `compactar`, `politica`, `tarefa`, `relatorio`, `modo`, `status-linha`, `mascarar`, `execucao`, `verificar`, `instalar`, `config migrar`, `validar`, `catalogo`, `stubs`, `avaliar`, `mapa`, `gastos`, `porque`, `atualizar`, `versao` |
| `rust/ferramentas/` | Binário `roteador-ferramentas` (só desenvolvimento): `corpus conferir|gravar`, `medir`, `troca --status|--reverter` |
| `commands/`, `skills/roteador-uso/` | `/roteador:roteador`, `/roteador:tarefas`, `/roteador:relatorios` e a skill de uso da sessão principal |
| `modelos/` | `config.json` (esquema v2), `regras.md` (vazio) e `env.exemplo`, copiados pelo `instalar` |
| `config/roteador.config.json` | Configuração do projeto de origem, lida pelas ferramentas de corpus e medição |
| `corpus/casos.json` | 109 casos sintéticos de contrato (política e ganchos), com a saída esperada |
| `corpus/catalogo/` | Biblioteca sintética de skills e agentes para os testes |
| `corpus/avaliar_casos.json` | Casos da calibração do classificador (`roteador avaliar`) |
| `docs/` | Plano 49, checklist, decisões, migração do VPS e registros históricos |

## Chave do motor de decisão (`.env`)

O classificador Jev exige uma chave da TypeSafe num arquivo `.env`, **sempre fora do git**:

| Arquivo | Vale para |
|---|---|
| `<projeto>/.claude/roteador/.env` | Só este projeto (o `instalar` cria, com permissão 600 e ignorado pelo git) |
| `~/.claude/roteador/.env` | Todos os projetos da máquina |

```bash
TYPESAFE_API_KEY=<sua chave>
# ROTEADOR_JEV_MODELO=<modelo>   (opcional)
```

A ordem de busca é: variável de ambiente, `.env` do projeto e `.env` do usuário. `ROTEADOR_ENV=<arquivo>` troca os dois `.env` por um só.
Sem a chave, o início da sessão mostra um aviso, `roteador validar` reprova e as mensagens seguem
só com atalhos e padrões. O `validar` também reprova `.env` que esteja no git ou que outros
usuários possam ler. `roteador modo` diz de onde a chave veio, sem mostrar o valor.

A chave só vai para `https://api.typesafe.ai`. Outro endereço exige `ROTEADOR_JEV_URL` no ambiente
ou no `.env` do usuário: a configuração de um repositório clonado não pode desviar a chave.

## Skills e agentes: como o roteador os acha

Não é preciso dizer onde eles ficam. A cada mensagem o roteador monta o catálogo com nome,
descrição e origem de cada um e o envia ao Jev. As fontes, em ordem de precedência:

| Fonte | O que cobre |
|---|---|
| Biblioteca (`catalogo.fontes`) | `.context/skills` e `.context/agents` do dotcontext |
| Suas pastas (`catalogo.pastas`) | Qualquer pasta: uma skill, uma coleção de skills, ou uma raiz com `skills/` e `agents/`. Aceita `~` e caminho relativo ao projeto |
| Descoberta | O que o Claude Code lê: `~/.claude`, o projeto e as pastas-pai até a raiz do repositório (`skills/`, `agents/`, `commands/`), plugins habilitados e a pasta da organização |
| Sessão | A lista que o próprio Claude Code registra na transcrição: embutidas, sincronizadas do claude.ai, `--add-dir`, subpastas |

```bash
bin/roteador catalogo          # o que foi achado, de onde veio e o que ficou de fora (e por quê)
bin/roteador catalogo --json
```

```json
"catalogo": { "pastas": ["~/minhas-skills", "docs/ia"], "fora_do_classificador": ["loop"] }
```

- **Escolha em duas etapas:** o Jev vê todas as skills com a descrição curta; as três melhores são
  relidas com a descrição completa e o começo do `SKILL.md`, e todas podem ser reprovadas.
- **Como a skill é usada:** a que o Claude Code carregou é chamada pela ferramenta Skill; a que está
  só em arquivo é lida pelo caminho. Um agente que o Claude Code não carregou tem o papel lido por
  um `general-purpose`.
- **Ficam de fora:** skills com `disable-model-invocation` (de qualquer fonte), desligadas em
  `skillOverrides`, cópias com a mesma descrição e as de `fora_do_classificador` (nome completo ou
  sem o plugin). `$nome` ainda chama a de uso manual, a cópia e a de `fora_do_classificador`.
- **Skill que vale sempre:** uma skill de descrição muito ampla, ou que uma regra global já aciona
  (ex.: `context7-mcp`), rouba a vez das específicas. Tire-a de todos os projetos no `.env` do
  usuário: `ROTEADOR_FORA_DO_CLASSIFICADOR=context7-mcp`. `roteador avaliar` mostra o efeito.
- **Prazo:** as duas consultas param aos 6 s do gancho, que tem 12 s; o resto fica para as gravações. Sem tempo para a
  releitura, vale a primeira resposta.
- **Limite:** uma consulta aceita 100 agentes e cerca de 2 mil skills. O que passa disso aparece em
  `roteador catalogo` como cortado e fica em `decisoes.jsonl` (`agentes_cortados`, `skills_cortadas`).
- **Classificador fora do ar:** valem o nível pedido (`#profundo`) e a decisão que a tarefa já tinha;
  sem nenhum dos dois, `nivel_em_falha`. Após 3 falhas seguidas de rede, prazo, 429 ou 5xx, os ganchos
  não o chamam por 5 minutos (falha `pausado`).
- **Nível mais certeiro no seu projeto:** `classificador.exemplos` soma até 8 exemplos por nível aos
  neutros da pergunta, como `{"dificil": ["change to the billing contract"]}`. Meça com
  `roteador avaliar` antes e depois.
- **Modelo mínimo por agente:** o modelo sai do nível da tarefa e vence o campo `model` do arquivo do
  agente. `modelo_minimo` no `config.json` dá um piso por especialista: `{"meu-revisor": "<modelo>"}`,
  em que `<modelo>` é o de um dos `niveis`. O piso só sobe o modelo, não muda o nível, e o nível pedido na mensagem
  (`#rapido`) o vence. Agente fora do mapa segue como antes; `roteador validar` acusa nome errado.
- **Primeira mensagem:** a lista da sessão só aparece na transcrição depois dela; vale então a última
  vista no projeto, somada à descoberta em disco.
- **Privacidade:** nomes, descrições e até 700 caracteres do `SKILL.md` das finalistas vão para a
  TypeSafe, com segredos mascarados. `"enviar_trecho": false` deixa de enviar o trecho e
  `"descoberta": false` limita o catálogo à biblioteca e às suas pastas.

A qualidade depende da `description` de cada skill: diga o que ela faz e quando usar.

## Economia de tokens no modo `on`

A sessão principal responde, confere e faz o que é curto (até cerca de 10 chamadas de ferramenta). Só
delega trabalho grande ou isolável, no modelo que o roteador indica. O modelo recomendado para ela é o
Opus 5.6 (`economia.modelo_coordenador`); troque com `/model`, porque o roteador não troca o modelo da
sessão. Como ela recebe todos os pedidos e cresce, o roteador cuida do tamanho:

| Automático | Controle |
|---|---|
| **Compactação por tamanho.** `/roteador:roteador on` e o `instalar` gravam o limite do Claude Code para o modelo recomendado (200 mil tokens), no mesmo lugar do `/autocompact` (`~/.claude/settings.json`). Vale para todas as sessões e subagentes desse modelo e não troca um limite já escolhido, seja o do modelo ou o geral (`autoCompactWindow` no topo do arquivo) | `/roteador:roteador compactar 200k` ou `auto` |
| **Compactação sem resumo.** O Jev diz o que ainda importa: saídas de ferramenta, relatórios de subagente e respostas longas dispensadas são encurtadas ou saem; o resto fica palavra por palavra, e o que você escreveu nunca é tocado. Leva menos de 1 s | `/roteador:roteador compactador jev` ou `claude` |
| **Resumo com as tarefas.** Quando a etapa acima não reduz o bastante (comum em sessão só de coordenação), falha ou você passa instruções ao `/compact`, vale o resumo do Claude Code. Ele mantém as tarefas abertas e os `agent_id` dos subagentes | sempre, exceto em `off` |
| **Resposta direta.** Pergunta simples, com a sessão até 200 mil tokens e em modelo igual ou superior ao do nível (Haiku, Sonnet, Opus), é respondida nela mesma, sem subagente. Em modelo de outra família, só se for o próprio modelo do nível | `/roteador:roteador direto 80k`, `on` ou `off` |
| **Sessão nova.** Quando o assunto muda e a conversa passa de 100 mil tokens, sugere abrir outra, uma vez por sessão | `economia.sessao_nova_acima_de` |

Os padrões ficam em `economia` no `config.json` (`compactar_em: 0` não mexe no limite). O `/clear`
continua manual: apagar a conversa sem pedido perderia contexto.

**Quem já usava uma versão anterior:** o `config.json` do projeto não é alterado. Se ele tem os valores
antigos em `economia` (`claude-haiku-5-5`, 130000 e 100000), eles continuam valendo: troque por
`claude-opus-5-6`, 200000 e 200000. Sem a seção `economia`, os padrões novos já valem. Nos dois casos,
rode `/roteador:roteador on` de novo para gravar o limite do Opus. Se já houver um limite geral (a 0.10.0
grava 200 mil), ele é mantido e vale também para o modelo recomendado, seja qual for: o `on` avisa que o
`compactar_em` do `config.json` não foi aplicado. Para outro valor, use `/roteador:roteador compactar`.

Cada compactação fica em `.claude/roteador/compactacoes.jsonl` (tamanhos, tempo e, se houve resumo, o
motivo). Desative o plugin `fast-jev-compaction`, se o tiver: os dois tratariam o mesmo evento.

### Consultas

| Comando | Responde |
|---|---|
| `roteador mapa <arquivo>` | Declarações do arquivo, com as linhas (Rust, Python, Dart, TypeScript e JavaScript). É aproximado: usa padrões de texto, não um analisador |
| `roteador gastos [--json]` | Consumo por modelo, tarefa e agente. O preço é de tabela; troque-o em `gastos.precos` |
| `roteador porque <skill>` | Por que a skill foi ou não indicada na última mensagem |
| `roteador catalogo enxugar` | Proposta de `skillOverrides` para as skills sem uso; nada é gravado |

### Modo `sombra`

`/roteador:roteador sombra` decide e registra como no modo `on`, mas nada chega à sessão: a compactação
pelo Jev também só fica registrada, e o resumo é o do Claude Code. Depois de alguns dias,
`roteador avaliar --sombra` mostra quantas skills indicadas batem com as que a sessão usou.

### Sem o classificador

Se ele não responde, a skill é escolhida pelas palavras da mensagem, só quando uma vence com folga.
O registro traz `skill_motivo: reserva`. Desligue com `classificador.reserva: false`.

### Pausa pela cota e retomada limpa

Ficam em `~/.claude/roteador-continuidade/config.json`:

| Chave | Padrão | Efeito |
|---|---|---|
| `pausa_cota_pct` | 90 | Uso da janela (5 horas ou 7 dias) em que a sessão é avisada para salvar o ponto e parar; 0 desliga |
| `retomada_limpa` | `true` | Retoma pelo ponto salvo, em conversa nova, quando a antiga é grande, a pausa foi longa e o ponto é posterior à sua última mensagem e de no máximo 10 minutos antes do limite |
| `retomada_limpa_min` | 60 | Pausa mínima, em minutos |
| `retomada_limpa_tokens` | 150000 | Tamanho mínimo da conversa |

O uso da cota só é informado pelo Claude Code à linha de status: sem `roteador status-linha`
configurado em `statusLine`, a pausa não acontece. A tarefa só é retomada sozinha se o relatório
`parcial` foi gravado; uma mensagem sua depois do aviso cancela a pausa.

## Relatórios de tarefa

Quem executa uma mudança ou pesquisa grava um relatório curto, sempre com os mesmos tópicos:

```bash
roteador relatorio salvar --tarefa T-20261226-0005 --tipo correcao --situacao concluida <<'FIM'
## Objetivo
Impedir que senhas em formatos comuns saiam para o classificador.

## O que foi feito
- **Cabeçalho `Basic`:** agora é mascarado (`rust/nucleo/src/mascarar.rs`).

## Resultado
Os formatos testados não vazam mais. Testes: passaram.

## Pendências
Nenhuma.
FIM
```

- O comando confere os tópicos, mascara segredos, preenche datas, branch e commits e grava em
  `.claude/roteador/relatorios/AAAA/MM/`, com permissão `600` e um `INDICE.md`. `concluida` fecha a
  tarefa; `parcial` e `bloqueada` a mantêm aberta. Salvar de novo atualiza o mesmo arquivo.
- Tipos: `correcao`, `funcionalidade`, `pesquisa` (o segundo tópico vira `## O que foi descoberto`)
  e `operacao`.
- Consulta: `/roteador:relatorios listar [--dias 30] [--tipo correcao]`, `/roteador:relatorios buscar '<palavras>'` (as
  aspas protegem apóstrofo e parênteses) e `/roteador:relatorios mostrar T-…`, ou os mesmos comandos em `roteador relatorio`.
- Se a tarefa mudou o repositório e a sessão vai parar sem relatório, ele é pedido uma única vez.
  A comparação é com a pasta do projeto: mudança feita só em outro worktree não aciona o lembrete.
  `"lembrete": false` desliga.
- O texto integral de cada subagente fica em `relatorios/brutos/`, mascarado, por 30 dias.
  Sem o roteador no projeto, ou com o modo `off`, nada é gravado.

| Chave | Padrão | Para quê |
|---|---|---|
| `relatorios.pasta` | `null` | Outra pasta, relativa ao projeto (ex.: `docs/relatorios`, para versionar) |
| `relatorios.lembrete` | `true` | Pedido de relatório ao parar |
| `retencao.tarefa_terminada_horas` | 12 | Tarefa sem relatório, com todos os subagentes parados e sem execução pendente, vira `concluida` |
| `retencao.tarefa_parada_dias` | 14 | Tarefa aberta sem atividade vira `abandonada`; uma mensagem com `@T-…` a retoma |
| `retencao.tarefa_final_dias` | 90 | Tarefa concluída ou abandonada é apagada |
| `retencao.sessao_dias` | 30 | Estado e cache de sessão |
| `retencao.brutos_dias` | 30 | Textos integrais dos subagentes |

A limpeza roda no início de uma sessão, no máximo uma vez por dia (o fechamento das tarefas
terminadas, em todo início); `0` desliga cada prazo. Relatórios,
tarefas à espera do dono ou de um limite e tarefas com execução pendente nunca são tocados.

## Instalação

Numa VPS de produção não compile: use o pacote da release (veja "Sem compilar", abaixo).

```bash
cd rust && cargo build --release && cd ..
mkdir -p bin && cp rust/target/release/roteador bin/roteador   # no Windows: roteador.exe
claude plugin marketplace add <repositório deste plugin>
claude plugin install roteador@roteador-claude --scope project
bin/roteador instalar --projeto . [--agendador systemd|cron|schtasks [--aplicar]]
```

Sem um `bin/roteador` que rode na máquina, os ganchos saem sem erro e o início da sessão
mostra um aviso com o comando para gerá-lo.

Sem compilar: cada tag `vX.Y.Z` publica pacotes prontos do plugin, com `bin/` preenchido, para
Linux (musl) e Windows. Baixe com `gh release download`, confira com `SHA256SUMS`, extraia, use a
pasta extraída no `claude plugin marketplace add` e rode `bin/roteador atualizar --adotar`.
Se o motor e o plugin ficarem em versões diferentes, o início da sessão diz qual ficou para trás.

As regras injetadas nas sessões são as de `.claude/roteador/regras.md`, que nasce vazio: escreva-o
e confira com `bin/roteador validar`, que avisa quando o projeto está sem regras.

O estado do projeto fica em `.claude/roteador/` (só `config.json` e `regras.md` vão
para o git) e o da continuidade em `~/.claude/roteador-continuidade/`. Sem o canal de
atualização, rode o `instalar --agendador` de novo depois de `claude plugin update`: o timer grava o
caminho resolvido do plugin. Desligar: `/roteador:roteador off`.

### Atualização automática

Uma vez por dia, no timer ou no início de uma sessão, o roteador procura uma release nova. Se houver,
baixa, confere a assinatura e o SHA-256, testa e ativa. Vale para as próximas sessões; as abertas
seguem na versão em que nasceram. Tudo fica em `~/.claude/roteador-plugin/`, o canal.

| Comando | Efeito |
|---|---|
| `roteador atualizar --adotar` | Cria o canal, aponta o marketplace para ele e corrige o agendador que o instalador gerou |
| `roteador atualizar` | Checa e atualiza agora |
| `roteador atualizar --voltar` | Reativa a versão anterior e bloqueia a que saiu; só uma maior entra sozinha |
| `roteador atualizar --estado` | Mostra a versão ativa, a anterior, a bloqueada, a última checagem e o último erro |

- Antes do `--adotar`, e quando o plugin vem de outra pasta (o repositório de desenvolvimento), o
  roteador só avisa que há versão nova. Nunca mexe nessa pasta.
- `ROTEADOR_ATUALIZACAO=automatica|avisar|desligada`, no `~/.claude/roteador/.env`. Padrão: `automatica`.
- A atualização executa o `claude` do PATH ou de `~/.local/bin`. Se ele estiver em outro lugar (o
  timer tem um PATH curto), ponha `ROTEADOR_CONTINUIDADE_CLAUDE=/caminho/claude` no mesmo arquivo. O
  `claude_bin` do projeto vale só para a retomada.
- O repositório é público: baixar não exige token. Se houver `ROTEADOR_GITHUB_TOKEN`, no mesmo arquivo,
  ou `gh auth token`, ele vai no pedido e precisa ser válido.
- A chave que assina fica só no segredo `CHAVE_DE_ASSINATURA` do GitHub Actions; a pública vai no
  binário (`rust/cli/src/chave-publica.bin`). Para trocá-la, publique antes uma versão que aceite as
  duas. Quem controla o repositório ou o Actions consegue assinar: a assinatura não protege desse caso.

Para desenvolver, sem o plugin instalado, aponte a raiz explicitamente com
`ROTEADOR_PLUGIN=<raiz do repositório>` (o `CLAUDE_PLUGIN_ROOT` do Claude Code tem
precedência quando existe).

## Verificação

No PC de desenvolvimento. Na VPS de produção, nada compila: faça push e confira o CI.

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

Versão 0.11.0. Para clonar e continuar em outra máquina:
`docs/CLONAR-E-CONTINUAR.md`. Progresso em `docs/checklist.md`, decisões em
`docs/decisoes.md` e mudanças em `CHANGELOG.md`.

- VPS: o plugin atende as sessões do monorepo desde 2026-12-24. O timer da continuidade usa
  `bin/roteador verificar` (`docs/migracao-vps.md`).
- Subagentes: `bin/roteador subagentes [--sessao <id>]` mostra o que cada um está fazendo, e
  `bin/roteador subagentes encerrar <id>...` tira da lista o que outra sessão já concluiu. A sessão
  principal recebe o andamento a cada 30 min (`andamento_min` no `config.json` da continuidade) e é
  avisada quando um deles para por limite.
- Licença: ainda nenhuma; o repositório é público e a escolha é do dono (D62).

## Fluxo de trabalho

- Gitflow (detalhes em `docs/gitflow.md`): `main` recebe só versões com tag `vX.Y.Z`;
  `dev` é a integração e a branch padrão; `feature/*` sai da `dev` e volta com `--no-ff`;
  `release/*` e `hotfix/*` voltam para `main` e `dev`.
- Commits em pt-br (`feat:`, `fix:`, `docs:`, `chore:`), comentários em pt-br.
- Remoto `origin` em `github.com/pwlimaverde/roteador-claude` (público). O CI
  (`.github/workflows/ci.yml`) roda nos pushes e PRs: formatação, clippy, testes,
  build de release, validação do plugin e binários para Linux (musl) e Windows.

## O que ficou de fora, de propósito

| Item | Motivo |
|---|---|
| Guardrails de produção | Regras de produção do Smart Core (tag `vX.Y.Z`, `deploy-prod`, prod do compose). Não roteiam nada; são do monorepo |
| Vigia | Serviço da máquina (VPS), não do roteador |
| `.claude/roteador/decisoes.jsonl`, `status.txt`, `modo`, `catalogo_sessao/`, `classificador.json`, `retencao.json`, `relatorios/`, `execucao/` | Dados de execução e cache da máquina (ignorados pelo git) |
| `~/.claude/roteador-continuidade/` | Estado da máquina |
| Stubs gerados das skills (`.claude/commands/*.md`) | Saída do gerador (`roteador stubs`), específica do catálogo do monorepo |

## Histórico

Extraído em 2026-12-24 a pedido do dono, para desenvolver o plano 49 fora do
monorepo. Os registros da extração e do porte estão em `docs/historico/`. O pipeline que
`execucao verificar` confere (branch de integração, workflows, job de deploy e padrão de tag) fica em
`extensoes.execucao.pipeline` da configuração.
