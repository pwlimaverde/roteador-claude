# Pendências para continuar o roteador-claude pela sessão de remote control

> Relatório de 2026-12-24, anterior à remoção do motor antigo: comandos de `python/`,
> `ferramentas/*.py` e `instalar/` não existem mais (ver `docs/migracao-vps.md`).

Data: 2026-12-24 · Base conferida: `dev` = `origin/dev` = `788c1fbf39658b85cc93648152a5bf87ce63ba8f`

> **Aviso: leia a seção 4 (Riscos) antes de executar qualquer passo.** A sessão remota
> roda como `root` neste servidor de produção, sem pedir confirmação.

## 1. Resumo

1. O porte do `hook` para Rust, a troca dos ganchos no VPS (M5.5) e o Remote Control estão
   feitos e publicados em `origin/dev`; o CI da `dev` está verde.
2. Nada foi tagueado nem publicado como release; o Python continua como referência.
3. O que falta é, em sua maioria, **decisão do dono** (plano 49 no monorepo, licença,
   primeira tag) e **observação** (duas semanas do M5.6).
4. Uma prova depende do PC Windows: `paridade_arquivos.py --concorrencia 12`.
5. A troca do timer da continuidade e o M5.6 **não** devem ser feitos agora.

Este arquivo não repete os documentos existentes; aponta para eles (seção 7).

## 2. Estado atual

"Verificado" = conferido em 2026-12-24 por comando neste servidor.

| Item | Estado | Como verificar | Situação |
|---|---|---|---|
| `dev` local e `origin/dev` | iguais em `788c1fb` | `git rev-parse dev origin/dev`; `git status --short --branch` | verificado (árvore limpa) |
| Unit `claude-rc-roteador` | `active` e `enabled` | `systemctl is-active claude-rc-roteador; systemctl is-enabled claude-rc-roteador` | verificado |
| Sessão `roteador-claude` conectada | log registra `Serving ...` e `Connected` (19:26 UTC) | `tail -20 /var/log/claude-rc-roteador.log` | verificado no log; **não verificado** na lista de sessões do app |
| Kill switch | desligado | `ls ~/.claude/roteador-desligado` (deve dar "não existe") | verificado |
| Ganchos manuais | 0 no global, 0 no `settings.json` do projeto; plugin habilitado no `settings.local.json` do projeto | `instalar/trocar-ganchos-vps.sh --status` | verificado |
| Backup da troca | existe, com `00-settings.json` e `manifesto.json` | `ls ~/.claude/roteador-troca-backups/20261224T215715838056Z-1240963` | verificado (conteúdo não lido) |
| Binário `bin/roteador` | presente (fora do git, D61) | `bin/roteador versao` | verificado pelo `--status` |
| Timer da continuidade | ativo, ainda em `continuidade.py --verificar` (Python do monorepo) | `systemctl cat roteador-continuidade.service \| grep ExecStart` | verificado |
| CI da `dev` | `success`, `completed`, `head_sha` = `788c1fb...` | `gh api repos/pwlimaverde/roteador-claude/actions/runs --jq '.workflow_runs[0] \| {head_sha,conclusion,status}'` | verificado |
| Tags e releases | nenhuma tag local; remoto só com `main` e `dev` | `git tag`; `git ls-remote --heads origin` | verificado (releases: `gh release list` não retornou nada) |
| Cache de plugins | `~/.claude/plugins/cache` **existe**, com `fast-jev-compaction` e `typesafe-ai`; **sem** cópia do `roteador` | `ls ~/.claude/plugins/cache` | verificado |
| Plano 49 no monorepo | arquivo `??` (não rastreado) | `git -C /opt/smartcore/ops/smart-core-assistant-v2 status --short` | verificado |
| Varredura de segredos | `git grep` de chaves vazio; `git ls-files` só com código e corpus sintético | seção 3, item 14 | verificado |
| Prova de trava no Windows | nunca rodada | seção 3, item 6 | **não verificado** |
| Deploy de DEV do monorepo (`79bfe6e2`) | sucesso reportado | `gh run list -R pwlimaverde/smart-core-assistant-v2 -L 3` | **não verificado** aqui (sem consulta ao monorepo, por regra) |

Correção a uma premissa: o `settings.local.json` da troca fica em
`smart-agent-config/.claude/settings.local.json` (monorepo, ignorado pelo git, modo 600),
**não** na pasta do roteador (lá não existe).

## 3. Pendências

Formato: o que é · por que importa · pré-requisito · passos · verificação · reversão · quem decide.

### 1. Sessão de remote control ativa — verificado

- **O que é:** `claude-rc-roteador.service` serve `/opt/smartcore/ops/roteador-claude` (nome `roteador-claude`, até 3 sessões, `MemoryMax=2G`).
- **Por que importa:** é o canal pelo qual o dono vai desenvolver.
- **Pré-requisito:** login do Claude Code do `root` válido e pasta confiável (D-RC3, já aceita).
- **Passos (no servidor):**
  ```bash
  systemctl status claude-rc-roteador --no-pager
  tail -20 /var/log/claude-rc-roteador.log     # procure "Connected"
  systemctl stop claude-rc-roteador            # parar agora
  systemctl disable --now claude-rc-roteador   # parar e não subir no boot
  systemctl enable --now claude-rc-roteador    # reativar
  systemctl reset-failed claude-rc-roteador    # após 5 falhas em 10 min
  ```
  Não pare a unit de dentro da própria sessão remota: ela corta a conexão em uso.
- **Verificação:** `is-active` = `active`; sessão `roteador-claude` na aba Code do app ou em claude.ai/code. Histórico: em 2026-12-24 a unit falhou uma vez com `Workspace not trusted` e subiu após a confiança ser aceita.
- **Reversão:** `systemctl disable --now claude-rc-roteador`.
- **Quem decide:** dono. Detalhes: `docs/remote-control.md`.

### 2. Risco do modo bypass (D-RC2) — verificado

- **O que é:** `--permission-mode bypassPermissions` com `IS_SANDBOX=1`, como `root`. A variável não cria sandbox.
- **Por que importa:** quem abrir a sessão pode ler segredos, parar containers, apagar arquivos e fazer push com a conta do `gh`, sem confirmação.
- **Decisão registrada:** mantido por decisão do dono em 2026-12-24 ("precisa ser bypass mesmo").
- **Mitigação opcional:** 2FA na conta do claude.ai, não compartilhar a conta nem a sessão, parar a unit quando não estiver desenvolvendo. Mudar o modo só com **nova decisão** do dono (editar `ExecStart`, `daemon-reload`, `restart`).
- **Reversão / quem decide:** dono.

### 3. Troca dos ganchos (M5.5), aplicada em 2026-12-24 — verificado

- **O que mudou:**
  - `/root/.claude/settings.json`: 6 ganchos manuais do roteador removidos (hoje `hooks` vazio). Backup em `/root/.claude/roteador-troca-backups/20261224T215715838056Z-1240963`.
  - `smart-agent-config/.claude/settings.json` (monorepo): `CwdChanged` e `FileChanged` removidos, commit `79bfe6e2` (merge na `dev` do monorepo).
  - `smart-agent-config/.claude/settings.local.json` (criado, não versionado): `statusLine`, `extraKnownMarketplaces` e `enabledPlugins` = `roteador@roteador-claude`.
- **Por que importa:** as sessões de `smart-agent-config` passam a usar o plugin (`bin/roteador hook`); sem ele ficariam sem ganchos.
- **Verificar:** `instalar/trocar-ganchos-vps.sh --status` (esperado: 0 ganchos manuais nos três arquivos, plugin habilitado, binário presente, confiança sim, kill switch desligado); numa sessão nova em `smart-agent-config`, `/hooks` mostra só ganchos do plugin.
- **Reverter:** `touch ~/.claude/roteador-desligado` (mudo na hora) e/ou `instalar/trocar-ganchos-vps.sh --reverter` (restaura o último backup, confere sha256 e recusa arquivo alterado depois; `--forcar` ignora). Depois, sessão nova e `/hooks`. A reversão **não** desfaz o commit `79bfe6e2` do monorepo: para isso seria preciso um `git revert` lá, só com pedido do dono.
- **Quem decide:** dono (já aprovou). Roteiro: `docs/migracao-vps.md`.

### 4. Ponto sensível: `/root/.claude/settings.json` foi tocado — verificado

- **Registro:** o dono havia pedido que `/root/.claude/settings.json` não fosse alterado. A troca (M5.5) o alterou, só para remover os 6 ganchos manuais do roteador, depois da aprovação do dono da troca em 2026-12-24 (`docs/checklist.md`, "Migração do VPS"). O restante do arquivo não foi mexido de propósito.
- **Reversão:** a do item 3 (`--reverter`).
- **Regra daqui em diante:** não editar esse arquivo fora do script de troca.
- **Decisão pendente do dono:** nenhuma; fica registrado.

### 5. Timer da continuidade ainda em Python (D65) — verificado

- **O que é:** `roteador-continuidade.timer` (ativo, a cada ~5 min) roda `continuidade.py --verificar` do monorepo; o gancho já é Rust.
- **Por que importa:** é o último pedaço do Python em uso; Python e Rust dividem estado e trava (provado 12/12 no Linux).
- **O que muda na troca (M5.6):** o `ExecStart` passa a `<plugin>/bin/roteador verificar`, o verificador vira o do Rust (`rust/cli/src/verificador.rs`, paridade 29/29) e o monorepo deixa de ser dependência do timer.
- **Pré-requisito:** duas semanas de observação (a partir de 2026-12-24) e aprovação do dono. **Não fazer agora.**
- **Passos (futuros):** `instalar/trocar-ganchos-vps.sh --aplicar` sem `--sem-timer`, depois `systemctl start roteador-continuidade.service` e `journalctl -u roteador-continuidade -n 20`.
- **Reversão:** `--reverter` (restaura a unit do backup mais recente) ou editar o `ExecStart` de volta.
- **Quem decide:** dono.

### 6. Prova de trava Python × Rust no Windows — não verificado

- **O que é:** no Windows, a trava do Python é `msvcrt.locking` (byte 0) e a do Rust é `File::try_lock` (`LockFileEx`, arquivo inteiro). Devem se excluir, mas só foi provado no Linux.
- **Por que importa:** sem exclusão, dois motores podem gravar o mesmo estado ao mesmo tempo.
- **Pré-requisito:** PC Windows com Python 3.10+, Rust 1.89+ e o repositório clonado (`docs/CLONAR-E-CONTINUAR.md`), ou o artefato `roteador.exe` do CI na pasta `bin/`.
- **Passos (no PC, PowerShell):**
  ```powershell
  git clone --branch dev https://github.com/pwlimaverde/roteador-claude.git
  cd roteador-claude
  cargo build --release --manifest-path rust/Cargo.toml
  mkdir bin -Force; copy rust\target\release\roteador.exe bin\roteador.exe
  python ferramentas/paridade_arquivos.py bin\roteador.exe --concorrencia 12
  ```
- **Verificação:** a saída fecha em 79/79 e 29/29 casos e `12/12` sessões sem erro (como no Linux). Qualquer erro de trava: **não usar o binário no PC**; abrir uma `feature/fix-trava-windows`.
- **Reversão:** não se aplica (só leitura de teste, em diretórios temporários).
- **Quem decide:** dono (executa); sem decisão pendente.

### 7. CI do GitHub — verificado

- **Estado:** última execução da `dev`: `success`, `completed`, `head_sha` = `788c1fbf39658b85cc93648152a5bf87ce63ba8f`.
- **Por que importa:** os builds `x86_64-unknown-linux-musl` (5,06 MB) e `x86_64-pc-windows-msvc` (4,68 MB) só existem no CI; os jobs usam runners do GitHub, não o `gh-runner` do servidor.
- **Passos:** `gh run list -R pwlimaverde/roteador-claude -L 5`; falha: `gh run view <id> -R pwlimaverde/roteador-claude --log-failed`.
- **Reversão / decisão:** não se aplica. Não trocar jobs para `self-hosted`.

### 8. Plugin fora do cache do Claude Code — verificado

- **Estado:** `~/.claude/plugins/cache` existe (com outros plugins), mas **não** tem cópia do `roteador`; ele roda direto da pasta do marketplace local (`/opt/smartcore/ops/roteador-claude`).
- **Risco:** se aparecer uma cópia do plugin no cache sem `bin/` (o binário não é versionado), os ganchos recuam para o Python (sonda de `bin/roteador versao`, D60/D63); ainda funciona, mais lento (~72 ms contra ~6 ms).
- **O que fazer se aparecer:** conferir `claude plugin list`; remover a cópia do cache ou reinstalar a partir da pasta; confirmar `bin/roteador versao` e `--status`.
- **Reversão:** `touch ~/.claude/roteador-desligado` em emergência.
- **Quem decide:** dono, só se precisar fixar uma versão.

### 9. M5.6 — aposentar o Python — verificado (pendente)

- **Depende de:** (a) duas semanas de observação a partir de 2026-12-24 (ou seja, **não antes de 2027-01-07**), (b) troca do timer (item 5), (c) aprovação do dono.
- **Observar nesse período:** sem gancho mudo, sem sessão parada sem retomada, `gancho_ms` no `decisoes.jsonl` dentro do `timeout` do `hooks.json`.
- **Não fazer agora.** Quem decide: dono.

### 10. Plano 49 no monorepo — verificado

- **Estado:** `smart-agent-config/doc_dev/planejamento/49-plano-roteador-modular.md` está não rastreado e desatualizado; a versão canônica é `docs/planejamento/49-plano-roteador-modular.md` deste repositório.
- **Risco:** um `git pull` que traga arquivo de mesmo nome será recusado.
- **Recomendado:** arquivo curto que aponta para este repositório, via branch + merge `--no-ff` na `dev` do monorepo (isto mexe no monorepo: faça numa sessão do monorepo, não na remota do roteador).
- **Verificação:** `git status --short` do monorepo sem `??`. **Reversão:** `git revert`. **Quem decide:** dono.

### 11. Licença — verificado

- **Estado:** nenhuma enquanto privado (D62). `claude plugin validate --strict` passa; só o diretório oficial exige licença.
- **Opções:** (a) manter sem licença, com "todos os direitos reservados" no README (recomendada enquanto privado); (b) MIT ou (c) Apache-2.0 ao publicar.
- **Passos se escolher:** `LICENSE`, campo `license` em `.claude-plugin/plugin.json`, linha no README, `feature/*` → `dev`. **Reversão:** `git revert`. **Quem decide:** dono.

### 12. Revisão única do repositório inteiro — verificado (pendente)

- **O que é:** passada de `code-review` sobre o repositório todo; cada fase só teve revisão do próprio diff.
- **Pré-requisito:** nenhum além da `dev` limpa. Fazer **antes** da primeira tag.
- **Passos:** na sessão remota, `/code-review` com o repositório como alvo; corrigir em `feature/*`; CI verde; marcar `[x]` no `docs/checklist.md` (linha "Revisão").
- **Verificação:** achados corrigidos registrados no checklist. **Reversão:** `git revert`. **Quem decide:** dono.

### 13. Primeira tag e release — verificado (nenhuma feita)

- **Estado:** zero tags e zero releases; `main` ainda no esqueleto.
- **Não fazer sem pedido do dono.** Passo descrito (`docs/gitflow.md`): `release/X.Y.Z` a partir da `dev` → merge em `main` + tag `vX.Y.Z` → backport na `dev`. Antes: itens 6 e 12.
- **Reversão:** tag não publicada, `git tag -d`; publicada, só com pedido do dono. **Quem decide:** dono (inclusive a versão; o código está em 0.5.0).

### 14. Segurança do repositório — verificado

- **Comandos (no servidor ou no clone do PC):**
  ```bash
  git ls-files | grep -E 'jsonl|sessoes|tarefas|execucao/|modo|status.txt|\.env'
  git grep -nE 'sk-[A-Za-z0-9_-]{20,}|ghp_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}'
  ```
- **Esperado, e obtido hoje:** o primeiro lista só `commands/tarefas.md`, `corpus/exemplos.jsonl`, `hooks/tarefas.py`, `modelos/legado/tarefas.md`, `python/roteador_motor/nucleo/tarefas.py` e `rust/{cli,nucleo}/src/tarefas.rs` (código ou corpus sintético mascarado); o segundo, **vazio**. `git grep 'sk-'` sem tamanho mínimo dá falso positivo (`task-notification`).
- **Se aparecer segredo:** revogar o segredo primeiro; reescrever histórico publicado só com pedido do dono. **Quem decide:** dono.

### 15. Python como referência — verificado

Não remover `python/`, `hooks/*.py` nem as cascas antes do M5.6: são o recuo dos ganchos, a base de paridade (`corpus.py`, `paridade_*.py`) e o motor do timer.

### 16. Deploy de DEV do monorepo (`79bfe6e2`) — não verificado

O push do merge disparou só o deploy de DEV do monorepo (sucesso reportado; não consultado aqui). Não há prod envolvida. Apenas registro.

### 17. O que não fazer — ver seção 5.

### 18. Builds Rust com limite — verificado (regra)

No servidor, sempre:
```bash
systemd-run --scope -p MemoryMax=2G -p CPUQuota=100% nice -n 19 ionice -c3 \
  cargo build --release --manifest-path rust/Cargo.toml
```
(pico medido: 393 MB). No PC, sem limite obrigatório. Depois de gerar o binário no servidor, troque-o de forma atômica (copiar para `bin/roteador.novo` e `mv`), porque as sessões de `smart-agent-config` o usam.

### Encontradas na revisão

**R1. Documentos desatualizados — verificado.**
- `docs/historico/PARA-SESSAO-SSH.md` ainda trata o porte do `hook` e a troca como pendentes (resumo, seções 5.2, 5.3 e checklist final).
- `docs/migracao-vps.md` abre com "preparada, NÃO executada" e tem "Segunda etapa" já cumprida.
- Fonte de verdade atual: `docs/checklist.md` (seções "Migração do VPS" e "Estado ... porte concluído e troca aplicada"). Ação: atualizar os dois em `feature/docs-estado`, mesclar `--no-ff` na `dev` (reversão: `git revert`; decide o dono, sem urgência).

**R2. Worktree e branches antigos — verificado.** Existe o worktree `/opt/smartcore/ops/roteador-claude-hook` (branch `feature/hook-rust-completo`, já mesclada) e ~20 branches `feature/*` locais já mescladas (D-GIT1). Limpeza: `git worktree remove /opt/smartcore/ops/roteador-claude-hook` e `git branch -d <b>` (o `-d` recusa o que não foi mesclado). Reversão: recriar do reflog. Dono decide.

**R3. Linha de status ainda em Python — verificado.** O `statusLine` do `settings.local.json` usa `entrada.py status-linha`; o Rust já tem `bin/roteador status-linha` (p50 1,9 ms). Trocar junto com o M5.6.

**R4. Relato da sessão no app — não verificado.** Só o log do servidor confirma `Connected`; abra o app e veja `roteador-claude` na lista.

## 4. Riscos

- **Bypass = root sem confirmação** (item 2). Qualquer comando vale na hora.
- **Servidor de produção compartilhado:** 2 vCPU e 7,8 GB. Build sem limite derruba a stack; a unit tem `MemoryMax=2G` e `OOMScoreAdjust=600`.
- **`git pull` muda os ganchos ativos** na próxima sessão de `smart-agent-config`. Kill switch: `touch ~/.claude/roteador-desligado`.
- **Binário fora do git:** trocar sem ser atômico pode quebrar um gancho em execução (a sonda `versao` mitiga, recuando para o Python).
- **Duas cópias, duas sessões:** não editar a mesma pasta pela sessão remota e por SSH ao mesmo tempo; o PC e o VPS só sincronizam por `origin/dev` (`git pull --ff-only`).
- **Textos injetados duplicados** em `hooks/roteador.py` e `rust/cli/src/roteador.rs`: mudar nos dois até o M5.6 (corpus e paridade acusam divergência).

## 5. O que não fazer na sessão remota

- Mexer no monorepo (`/opt/smartcore/ops/smart-core-assistant-v2`), em containers, nas units do monorepo (`claude-rc.service`, `roteador-continuidade.*`), em `/opt/smartcore/prod` ou `/opt/smartcore/dev`.
- Ler, imprimir ou editar `/root/.claude.json` e `/root/.config/gh/hosts.yml`; gravar segredo em arquivo, log ou chat.
- Editar `/root/.claude/settings.json` fora do script de troca.
- Deploy, tag, release, PR, `push --force` ou commit direto na `main`, sem pedido explícito.
- Aprovar environments de produção ou disparar workflows do monorepo.
- Parar `claude-rc-roteador` de dentro da própria sessão.

Fluxo permitido: `feature/*` a partir da `dev`, commits em pt-br, merge `--no-ff` na `dev`, `git push origin dev` sem forçar (`docs/gitflow.md`).

## 6. Checklist final

- [ ] Abrir o app e ver `roteador-claude` conectada (item 1, R4)
- [ ] `git fetch` e `dev` igual a `origin/dev`
- [ ] `instalar/trocar-ganchos-vps.sh --status` sem ganchos manuais e com plugin habilitado
- [ ] Rodar as verificações de segurança (item 14)
- [ ] No PC: `paridade_arquivos.py --concorrencia 12` no Windows (item 6)
- [ ] Dono: decidir o plano 49 no monorepo (item 10; recomendado: ponteiro)
- [ ] Dono: manter sem licença enquanto privado ou escolher uma (item 11)
- [ ] Atualizar `PARA-SESSAO-SSH.md` e `migracao-vps.md` (R1)
- [ ] Limpar worktree e branches já mescladas (R2)
- [ ] Revisão única com `code-review` (item 12)
- [ ] Observação de duas semanas (até 2027-01-07), depois trocar o timer (item 5)
- [ ] Dono: aprovar o M5.6 (item 9)
- [ ] Dono: pedir a primeira tag e release (item 13)

## 7. Referências

- `docs/checklist.md` — estado de cada fase e da migração
- `docs/decisoes.md` — D60 a D65, D-RC1 a D-RC3, D62
- `docs/remote-control.md` — operação da unit e risco do bypass
- `docs/migracao-vps.md` — roteiro, validação e reversão da troca
- `docs/historico/plano-porte-hook-rust.md` — porte e medições
- `docs/CLONAR-E-CONTINUAR.md` — PC e sincronização com o VPS
- `docs/historico/PARA-SESSAO-SSH.md` — pendências anteriores (desatualizado, ver R1)
- `docs/gitflow.md` — fluxo de branches
- `ops/claude-rc-roteador.service.example` — cópia da unit
- `instalar/trocar-ganchos-vps.sh` — troca, `--status` e `--reverter`
- `ferramentas/paridade_arquivos.py` — prova de trava e paridade
