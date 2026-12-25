# Check-list do desenvolvimento (plano 49)

> Registro de decisões e etapas passadas. Trechos que citam o motor antigo (`python/`, `*.py`,
> `instalar/`) valem como histórico: ele foi removido na 0.5.0. O que vale hoje está no `README.md`.

Fonte: `docs/planejamento/49-plano-roteador-modular.md`. Cada caixa fecha com o SHA
do commit que a entrega (`- [x] ... (abc1234)`). Decisões tomadas onde o plano é
omisso ou está errado: `docs/decisoes.md`.

Convenção: branch `feature/<fase>` a partir da `dev`, merge `--no-ff` local, revisão
(skill `code-review`) antes do merge, sem remoto, sem tag, sem push.

Linha de base (antes da fase 1): `python3 -I -m unittest discover -s hooks` = 108
testes, 10 falhas e 9 erros, todos por acoplamento de caminhos ao monorepo.

## Fase 0 — preparação

- [x] Ler o plano 49 inteiro, o README e o histórico do repositório (6f986dd)
- [x] `docs/checklist.md` (este arquivo) e `docs/decisoes.md` (6f986dd)
- [x] Revisar `hooks/avaliar_casos.json` para dado pessoal (pendência da verificação anterior) (6f986dd)
- [x] Revisar `corpus/exemplos.jsonl` para dado pessoal (caminho, ID de modelo, horário, máquina) (6f986dd)

## Fase 1 — desacoplamento e remendos (Python)

Aceite: testes novos do plano (seção 7, fase 1) passando; toda a suíte roda dentro deste
repositório sem depender do monorepo; nenhum formato de arquivo ou saída quebrado.

- [x] 1.0 Caminhos configuráveis: `ROTEADOR_HOME`, `ROTEADOR_ESTADO`, `ROTEADOR_CATALOGO`, `ROTEADOR_RAIZ` (e `ROTEADOR_CONFIG`, `ROTEADOR_RAIZ_REPOSITORIO`), valor atual como padrão (2ded3eb)
- [x] 1.0 Testes rodam neste repositório (catálogo sintético de teste, sem `.context` real) (2ded3eb)
- [x] 1.1 (defeito 2) Retorno interno testado antes do `s.update`: não zera situação, tentativas nem limite (8c0dd2d)
- [x] 1.2 (defeito 1) `PostToolUse(Agent|Task)` grava `ultimo_despacho`; `StopFailure` copia para `limite.despacho`; retomada prefere o despacho (8c0dd2d)
- [x] 1.3 (N1) Forma com guarda para o gancho do roteador (documentada; settings global NÃO é alterado nesta etapa) (8c0dd2d; aplicação no VPS pendente de aprovação)
- [x] 1.4 (defeito 5) Modo gancho só com stdin não-TTY e `hook_event_name == UserPromptSubmit`; senão uso, sem registrar (8c0dd2d)
- [x] 1.5 (defeito 8) `stub-skill` só no comentário ancorado no início do prompt (8c0dd2d)
- [x] 1.6 (N2/15) `acordada` gravada ao emitir o despertar (`despertar_em`, `despertar_ids`); `StopFailure` decide por `despertar_em` < 30 min (8c0dd2d)
- [x] 1.7 (defeito 16) Relatório `entregue_pendente`, confirmado no `Stop`, devolvido no `StopFailure` ou após 30 min (8c0dd2d)
- [x] Eventos de log novos: `despacho_registrado`, `despertar_confirmado`, `relatorio_devolvido`, `retorno_interno_ignorado` (8c0dd2d)
- [x] Testes do aceite: notificação em sessão `limite` mantém estado; `StopFailure` pós-despertar não chama `registrar_limite`; `stub-skill:x` no meio é roteado; chamada sem stdin não grava; retomada com despacho usa o especialista do despacho (8c0dd2d)
- [x] Suíte completa verde (registro da execução) (171 testes OK, 8c0dd2d)
- [x] Revisão `code-review` e correção dos achados (2 achados corrigidos: PreToolUse e despacho velho; 8c0dd2d)
- [x] Merge na `dev` (4be0701)

## Fase 2 — política, regras, estado por sessão, verificador paralelo (Python)

Aceite: executor falso prova 2 retomadas em paralelo e a 3ª esperando; avaliação offline
mostra opus ≤ 45% no corpus registrado sem rebaixar `dificil` conhecido; contexto do modo
`on` < 1.200 caracteres; duas sessões com status diferentes.

- [x] 2.1 (defeito 3) Verificador seleciona e lança `--retomar <sid>` destacado, trava por sessão, máximo 2 em paralelo, timeout próprio, PID gravado e recuperação de PID morto; sinais em toda passada (d8cc1f9)
- [x] 2.2 (defeito 4) Política v2: escalada por confiança só `simples → rotina`; continuação herda nível, mas desce com `simples` ≥ 0,8 e risco < 0,3; atrás de `politica.versao` (d8cc1f9)
- [x] 2.2 Avaliação offline (`avaliar_roteador.py --gravado`) sobre o corpus registrado, sem Jev (d8cc1f9)
- [x] 2.3 (defeito 6) Regras do dono no `SessionStart` (todas as `source`), lembrete de uma linha por mensagem; `REGRA_COORDENADOR` segue por mensagem no `on`; atrás de `regras.no_inicio` (d8cc1f9)
- [x] 2.4 (10, 12, N4, N6) `sessoes/<sid>.json` com última decisão com nível perguntado; modo `skills` não grava `nivel_final`; `--cli status-linha` por sessão; `decisoes.jsonl` só auditoria com rotação sob trava (N8) (d8cc1f9)
- [x] 2.5 (defeito 11) Caminho único dos ganchos: documentado e preparado no script de troca (aplicação pendente de aprovação) (documentado em docs/historico/ganchos-registrados.md; script na migração)
- [x] 2.6 (defeito 9) `skills_manuais` → `skills_com_stub` + `skills_fora_do_classificador`; validador acusa a chave antiga (d8cc1f9)
- [x] 2.7 (N7) `intervalo_min` lido do `config.json` local; modelo com 5 (VPS) e 15 (Windows) (d8cc1f9; aplicação no VPS na migração)
- [x] Testes do aceite (executor falso paralelo, tamanho do contexto, status por sessão, distribuição de níveis) (hooks/test_fase2.py, d8cc1f9)
- [x] Suíte completa verde (196 testes OK, d8cc1f9)
- [x] Revisão `code-review` e correção dos achados (2 achados corrigidos: PID velho e teto do SessionStart; d8cc1f9)
- [x] Merge na `dev` (2b4ac71)

## Fase 3 — identidade de tarefa (Python)

Aceite: caso de 22/12 simulado (duas tarefas, limite na B, retomada instrui especialista e
`agent_id` de B); "ok", "pode seguir", "commita" ficam na tarefa aberta; pedido sem relação
cria tarefa nova.

- [x] 3.1 `tarefas.py`: criar, ler, listar, transicionar; índice com contador diário sob trava (`T-AAAAMMDD-NNNN`) — 8536c12
- [x] 3.2 Pergunta `tarefa` (choice entre até 5 abertas + `nova`, limiar 0,6), atalho `@T-…`, `tarefa_corrente` na sessão, linha `tarefa: T-…` no contexto; `>>` e `/comando` não zeram a tarefa (defeito 7) — 8536c12
- [x] 3.3 `PostToolUse(Agent|Task)` liga `agentId` à tarefa corrente; `SubagentStop` atualiza estado e guarda 500 caracteres — 8536c12
- [x] 3.4 `StopFailure` → `tarefa_no_limite`; instrução de retomada cita `T-…`, decisão e `agent_id` — 8536c12
- [x] 3.5 `execucao.py iniciar --tarefa T-…` (opcional); `execucao_slug` volta para a tarefa — 8536c12
- [x] 3.6 Comando `/tarefas` e `--cli tarefas listar|mostrar|fechar` — 8536c12
- [x] 3.7 Migração: execuções em aberto sem tarefa ganham `T-migr-<slug>` — 8536c12
- [x] Tarefa `em_andamento` sem atividade há 7 dias volta a `aberta` — 8536c12
- [x] Teste de concorrência do contador (`multiprocessing`) — 8536c12
- [x] Testes do aceite (caso 22/12, continuações curtas, pedido novo) — 8536c12
- [x] Suíte completa verde — 0d65dce (215 testes OK)
- [x] Revisão `code-review` e correção dos achados — 0d65dce (4 achados corrigidos)
- [x] Merge na `dev` — a3fe7ff

## Fase 4 — modularização e plugin (Python)

Aceite: `claude plugin validate` passa; corpus pelo ponto de entrada confere; nenhum import
de `adaptadores`/`portas` em `nucleo` (grep); instalação em diretório temporário testada.

- [x] 4.1 Pacote `python/roteador/` com `nucleo/`, `portas/`, `adaptadores/`, `extensoes/` (+ `aplicacao/`), regra de dependência — c29a602 — `python/roteador_motor/` (nucleo, portas, adaptadores, extensoes); parcial: o corpo de `roteador.py`/`continuidade.py` fica em `hooks/` como aplicação (D30)
- [x] 4.1 Cascas de compatibilidade com os caminhos e CLIs atuais — c29a602 — `hooks/armazem.py` casca; `hooks/*.py` seguem executáveis no layout antigo
- [x] 4.2 Ponto de entrada único `entrada.py hook` (despacha por `hook_event_name`; N9) — c29a602 — `python/entrada.py hook`
- [x] 4.3 Configuração v2 + migração v1→v2 com backup `.v1.bak`; `regras.md`; extensões `prevc`, `execucao`, `entrega_continua`, `regras_projeto` — c29a602 — `nucleo/config.py`, `modelos/config.json`, `modelos/regras.md`, `extensoes/*`
- [x] 4.4 `.claude-plugin/plugin.json` (`userConfig` sensível), `marketplace.json`, `hooks/hooks.json` com `${CLAUDE_PLUGIN_ROOT}` — c29a602
- [x] 4.4 `commands/roteador.md`, `commands/tarefas.md`, `skills/roteador-uso/SKILL.md` — c29a602
- [x] 4.5 `corpus/`: 60 a 100 casos sintéticos (evento + estado antes + respostas falsas → saída + estado depois), revisados para dado pessoal — c29a602 — `corpus/casos.json` (100 casos: 38 política + 62 ganchos)
- [x] 4.6 `roteador instalar` (projeto + agendador) testado em diretório temporário — c29a602 — `python/instalar.py`, testado em diretório temporário
- [x] 4.8 Agendador grava caminhos resolvidos (estado e executável) na unit/cron/schtasks — c29a602 — `adaptadores/agendadores.py`
- [x] Verificação de camadas por script (`ferramentas/checar_camadas.py`) — c29a602 — `ferramentas/checar_camadas.py` OK
- [x] `claude plugin validate` (se disponível sem tocar sessões) — c29a602 — `claude plugin validate --strict .` passou (só a licença e o ícone faltam para o diretório oficial)
- [x] Workflow de CI pronto (`.github/workflows/ci.yml`), pendente de remoto — c29a602 — `.github/workflows/ci.yml` (pendente de remoto)
- [x] Suíte completa verde — 0a86522 (242 testes OK; corpus 100/100; ruff F/E9 limpo)
- [x] Revisão `code-review` e correção dos achados — 0a86522 (1 achado corrigido: projeto sem configuração)
- [x] Merge na `dev` — bcbf3d1

## Fase 5 — motor em Rust

Aceite: paridade de 100% no corpus (ou cada diferença listada e aceita); binário musl
< 6 MB; `roteador hook` sem Jev com p50 < 10 ms.

- [x] Documentação das bibliotecas (`docs/libs/ureq.md`, `docs/libs/clap.md`, `docs/libs/serde.md`) com versão conferida na Context7 (4c28ece)
- [x] M5.1 Crate `nucleo`: tipos, `mascarar`, `interno`, `politica::decidir`, máquinas de estado, configuração v2, sem E/S; 16 testes de unidade (3a63f3d, c2f18bc)
- [x] M5.2 Crate `cli`: clap 4.6, `File::try_lock`, gravação atômica (com retentativa no Windows); subcomandos `politica`, `tarefa`, `modo`, `status-linha`, `mascarar`, `versao` em Rust (304a614, 41df0c8)
  - [x] `hook` nativo para kill switch, evento sem nome e evento fora da lista (p50 2,1 ms contra 45,7 ms; 2 casos de corpus provados sem o Python no CI, com motor falso); código 2 só no `FileChanged`; revisão `code-review` (9 achados) corrigida (8b850ea, ver merge)
  - [x] H1 estado da continuidade, trava e log (e10bd67, 7075e92)
  - [x] H2 `CwdChanged`, `FileChanged` (código 2), `Stop`, `StopFailure`, `Notification` (7075e92)
  - [x] H3 `PreToolUse`/`PostToolUse`/`SubagentStop` (7075e92)
  - [x] H4 `SessionStart` (7075e92)
  - [x] H5 classificador `gravado`, `regras` e HTTP (`ureq` 3.6 + rustls 0.23/`ring`), testado só contra servidor local falso (6659663)
  - [x] H6 `UserPromptSubmit` inteiro (c0a4f50)
  - [x] H7 `hook` inteiro sem delegar, `execucao` e `config migrar` nativos; pânico vira registro e código 0 (2cf034e); provas no CI: corpus no Rust com motor Python falso, `paridade_arquivos.py` byte a byte e concorrência, CLI 43/43 (fe19934)
  - [x] `verificar` e `instalar` em Rust, `Delegado` removido do `main.rs`: nenhum comando chama o Python (a9887d7, merge 5456dbe); paridade 79/79 + 29/29 de `verificar`/`instalar` com `claude` falso, concorrência 12/12, CLI 43/43, `cargo test` 41 (D55 a D59)
  - [x] Revisão `code-review` do H7 (6 achados: 4 importantes, 2 menores): 4 corrigidos e 2 mantidos com motivo (D63, D64; merge 2c3da28); ajuste da paridade ao estilo de aspas do `argparse` de cada versão do Python (be9823f)
- [x] M5.3 Paridade Python × Rust: corpus 100/100 (38 de política em Rust puro, 62 de gancho pela delegação) e `ferramentas/paridade_cli.py` 21/21; jobs `paridade` no CI (096435a, 40b88c4)
- [x] M5.4 Matriz de build (`x86_64-unknown-linux-musl`, `x86_64-pc-windows-msvc`) no CI com teste de tamanho < 6 MB e `ferramentas/medir_partida.py` (096435a)
  - [x] Medido aqui (linux-gnu, release): binário 2,3 MB; `politica` p50 2,3 ms / p95 3,0 ms; `status-linha` p50 1,9 ms (Python: 41,6 e 63,1 ms)
  - [x] Build musl e Windows no CI (51665601079): musl 5,06 MB e `hook UserPromptSubmit` p50 4,4 ms; Windows 4,68 MB e 15,2 ms (custo de criar processo: lá até a `politica` leva 7,3 ms); correção do `medir_partida.py` (860e990)
  - [x] Aceite `hook` p50 < 10 ms: `UserPromptSubmit` 5,9 ms (p95 7,4), `Stop` 2,2 ms, contra 72 ms no Python; binário glibc 5,0 MB (`ferramentas/medir_partida.py`, 60 execuções)
- [x] `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (16 ok), build release com `systemd-run MemoryMax=2G CPUQuota=100%`, pico 393 MB (41df0c8)
- [x] Revisão `code-review` (10 achados: 5 importantes, 5 menores) e correção de todos (c2f18bc, 41df0c8, 80cdd7f, 40b88c4)
- [x] Merge na `dev` (88bc8e9)
- [x] M5.5 Troca dos ganchos no VPS — aplicada em 2026-12-24 por aprovação do dono (ver "Migração do VPS")
- [ ] M5.6 Aposentadoria do Python — **pendente, não aprovado** (o porte e o M5.5 estão feitos; faltam as 2 semanas de observação a partir de 2026-12-24, a troca do timer para `bin/roteador verificar` e a aprovação do dono)

## Fase 6 — segundo projeto (simulado)

Aceite: instalação do zero num diretório temporário fora do repositório, com o comando de
instalação, e uma tarefa roteada e retomada (simulada, sem Jev).

- [x] Simulação em `mktemp -d` (projeto sem dotcontext, catálogo só de `.claude/`), script reprodutível `ferramentas/simular_segundo_projeto.sh`, `SIMULAÇÃO OK` com o motor Python e com o binário Rust (9d580fa, 5c344d4)
- [x] Registro do resultado em `docs/historico/simulacao-segundo-projeto.md` (d38b5d8, 5c344d4)
- [x] Simulação no CI (job `plugin`)
- [x] Revisão `code-review` (7 achados: 3 importantes, 4 menores) e correção de todos (5c344d4)
- [x] Merge na `dev` (d17c4b4)

## Migração do VPS (M5.5 / 4.7) — executada em 2026-12-24

Aprovada pelo dono em 2026-12-24 (troca dos ganchos e commit no monorepo).

- [x] Kill switch no gancho e no verificador (`ROTEADOR_DESLIGADO=1` ou `~/.claude/roteador-desligado`) (403f9f5)
- [x] Script de troca reversível (`instalar/trocar-ganchos-vps.sh`): modo seco por padrão, backup com sha256 antes e depois, kill switch durante a troca, timer parado, restauração automática em erro, `--reverter` (settings local por chave, resto byte a byte) e `--status` (3c75320, 552e021, 274b5ae)
- [x] Testes: `hooks/test_migracao.py` (26) e conferência com cópias dos arquivos reais num `CLAUDE_CONFIG_DIR` temporário, sem `systemctl` (274b5ae)
- [x] Checklist de validação pós-troca e de reversão (`docs/migracao-vps.md`) (a9bd6f1, 274b5ae)
- [x] Revisão `code-review` em duas passadas (10 + 9 achados) e correção de todos (552e021, 274b5ae)
- [x] Commit no monorepo tirando `CwdChanged`/`FileChanged` de `smart-agent-config/.claude/settings.json` (só esse arquivo, 29 linhas), `feature/roteador-hook-rust` mesclada `--no-ff` na `dev` do monorepo (merge 79bfe6e2; o push disparou só o deploy de DEV)
- [x] Binário release gerado no VPS com o wrapper de memória e copiado para `bin/roteador` (fora do git, D61); o script confere `bin/roteador versao` antes de trocar
- [x] Simulação (modo seco) conferida e troca aplicada com `--aplicar --sem-timer`: 6 ganchos manuais saíram do `/root/.claude/settings.json`, plugin habilitado no `settings.local.json` da pasta; backup em `~/.claude/roteador-troca-backups/20261224T215715838056Z-1240963`
- [x] Validação: `--status` (0 gancho manual nos três settings, plugin habilitado, binário presente, confiança da pasta sim, kill switch desligado); `SessionStart`, `Stop` e `UserPromptSubmit` pelo comando exato do `hooks/hooks.json`, com estado isolado e classificador gravado (sem Jev), código 0 e arquivos de estado gravados
- [x] Timer da continuidade **não** trocado (`--sem-timer`): segue no `continuidade.py --verificar` do monorepo, porque esta etapa não podia tocar nos timers da continuidade; a troca dele é passo do M5.6
- Reverter: `instalar/trocar-ganchos-vps.sh --reverter` (restaura do último backup) ou o kill switch `touch ~/.claude/roteador-desligado`

## Fechamento

- [x] Plano 49 atualizado com o status de implementação (cópia deste repositório) (8553180)
- [ ] Plano 49 na cópia do monorepo — **pendente** (o commit aprovado no monorepo foi só o do `settings.json`)
- [x] README atualizado (layout, Rust, verificação, kill switch, estado) (8553180)
- [x] CHANGELOG (8553180)
- [x] LICENSE — sem licença enquanto o repositório for privado, por decisão do dono (D62)
- [~] Revisão: `code-review` em cada fase e na migração, com todos os achados corrigidos antes do merge; **pendente:** uma passada única sobre o repositório inteiro (recomendada antes da primeira tag)
- [x] Varredura de segredos e dados em `dev` 8f67cf6 (2026-12-24): `git grep` de padrões de chave vazio; `git ls-files` só com código e o corpus sintético mascarado (`corpus/exemplos.jsonl`)
- [x] Varredura repetida no fechamento (136 arquivos): sem chave real (a única "chave privada" é o caso sintético `MIIabc` do teste de máscara), sem `.env`, `settings.local.json` nem estado de execução; nome da máquina tirado de um comentário herdado (`hooks/roteador.py:68`)
- [x] Remoto e CI — remoto `origin` publicado (`main` e `dev`, privado); CI roda a cada push na `dev` (rust, python 3.10/3.12, paridade, plugin, binários musl e Windows como artefato)

## Remote Control do repositório

- [x] Unit separada `/etc/systemd/system/claude-rc-roteador.service` criada e habilitada; cópia em `ops/claude-rc-roteador.service.example`; guia em `docs/remote-control.md` (D-RC1)
- [x] `claude-rc.service` do monorepo conferido ativo e com a unit inalterada (sha256 igual antes e depois)
- [x] Confiança da pasta aceita pelo diálogo do Claude Code, por autorização do dono (D-RC3); `claude-rc-roteador` ativa e conectada

## Publicação (2026-12-24)

- [x] Fases 5 e 6 e o Remote Control mesclados na `dev` e publicados em `origin/dev` (base conferida: 8f67cf6 + este commit)
- [x] `feature/migracao-vps` revisada e mesclada na `dev` (ver seção da migração)
- [x] Guia de clone para o PC (`docs/CLONAR-E-CONTINUAR.md`); só `main` e `dev` no remoto, as `feature/*` locais já mescladas ficam fora (D-GIT1)

## Estado em 2026-12-24 (fim da etapa)

- [x] `feature/migracao-vps` revisada (duas passadas) e mesclada na `dev`; troca NÃO executada
- [x] Porte do `hook` para Rust: todos os eventos sem o Python, paridade 100/100 no corpus, 79/79 em arquivos e 43/43 na CLI; `verificar` e `instalar` seguiam delegados nesse momento (concluídos depois; ver a seção seguinte)
- [x] README, CHANGELOG e plano 49 deste repositório atualizados (8553180, merge 447eb39)
- [x] Confiança da pasta aceita e `claude-rc-roteador` reiniciada (D-RC3)

## Estado em 2026-12-24 (porte concluído e troca aplicada)

- [x] Pasta principal do roteador sincronizada (`git pull --ff-only`, sem reset); `claude-rc-roteador` ativa durante todo o trabalho
- [x] Porte para Rust concluído: todos os comandos no binário, nenhum delegado; `dev` publicada (merges 5456dbe, be9823f, 2c3da28)
- [x] Ganchos do plugin pelo `bin/roteador`, com sonda `versao` e recuo para o Python se o binário não rodar (D60, D63)
- [x] Troca dos ganchos no VPS aplicada e validada; timer da continuidade inalterado
- [x] Clone de conferência da `dev` em diretório temporário: árvore limpa, SHA igual ao `origin/dev`, `docs/CLONAR-E-CONTINUAR.md` presente, busca de chaves vazia; diretório apagado
- [ ] Pendentes: M5.6 (não aprovado), plano 49 no monorepo, passada única de revisão antes da primeira tag, `paridade_arquivos.py --concorrencia 12` no PC Windows antes de usar o binário lá
