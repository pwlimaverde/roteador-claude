# Pendências do roteador-claude para a sessão SSH

Data: 2026-12-24

> **Não execute nada sem ler a seção de riscos** (seção 6). Este servidor atende
> clientes reais; a sessão SSH roda como root.

Documento autocontido para uma sessão do Claude Code aberta no PC do dono e conectada
por SSH ao servidor `srv1321059`. Quem lê não tem o histórico da conversa que gerou
este relatório: tudo o que importa está aqui ou nos arquivos citados na seção 9.

Legenda do estado: **verificado** = conferido por leitura ou comando ao escrever este
documento; **informado** = relatado por agente anterior, sem conferência; **não
verificado** = não foi possível conferir.

## 1. Resumo

1. Pronto: repositório publicado (`origin/dev` igual à `dev` local), CI verde no GitHub
   (Python, plugin, Rust, paridade, binários musl e Windows) e Remote Control ativo.
2. A confiança da pasta do roteador já foi aceita (decisão D-RC3); a unit
   `claude-rc-roteador` está `enabled` e `active`. Sobra só conferir no app.
3. Bloqueia a troca dos ganchos (M5.5): aprovação do dono e um commit no monorepo
   tirando `CwdChanged` e `FileChanged` do `settings.json` rastreado.
4. Desenvolvimento pendente (não é configuração): porte do `hook` para Rust (H1 a H7).
5. Depende do dono: aprovar a troca, escolher a licença, decidir o destino da cópia do
   plano 49 no monorepo e quando abrir a primeira versão.

## 2. Estado atual

| Item | Estado | Como verificar |
|---|---|---|
| Repositório `/opt/smartcore/ops/roteador-claude`, remoto `origin` = `https://github.com/pwlimaverde/roteador-claude.git` (privado), branch padrão `dev` | verificado | `git -C /opt/smartcore/ops/roteador-claude remote -v` |
| `dev` local = `origin/dev` = `7a6e9c2` antes deste documento (0 à frente, 0 atrás) | verificado | `git fetch origin && git rev-list --left-right --count dev...origin/dev` → `0 0` |
| Gitflow (`feature/*` → `dev` com `--no-ff`; `main` só por `release/*` e `hotfix/*`) | verificado | `docs/gitflow.md` |
| `feature/migracao-vps` mesclada na `dev` | verificado | `git branch --merged dev \| grep migracao-vps` |
| Unit `/etc/systemd/system/claude-rc-roteador.service` igual à cópia `ops/claude-rc-roteador.service.example` | verificado | `diff ops/claude-rc-roteador.service.example /etc/systemd/system/claude-rc-roteador.service` |
| Unit habilitada e rodando (desde 2026-12-24 19:26 UTC); log diz `Connected` | verificado | `systemctl status claude-rc-roteador --no-pager`; `tail -5 /var/log/claude-rc-roteador.log` |
| Confiança da pasta do roteador aceita (D-RC3) | verificado (pela unit ativa e pela D-RC3) | `systemctl is-active claude-rc-roteador` → `active` |
| Sessão `roteador-claude` visível no app | não verificado (depende da conta do dono) | app Claude, aba Code, ou claude.ai/code |
| `claude-rc.service` do monorepo intacto e ativo | verificado | `systemctl is-active claude-rc` |
| CI: execução da `feature/migracao-vps` com os 7 jobs em `success`; a do último merge (`7a6e9c2`) também em `success` | verificado | `gh run list -R pwlimaverde/roteador-claude -L 5` |
| Ganchos do VPS ainda manuais (global 6, projeto 2), plugin não habilitado, timer no `continuidade.py` antigo, kill switch desligado, nenhum backup de troca | verificado | `instalar/trocar-ganchos-vps.sh --status` |
| Confiança da pasta `smart-agent-config` (exigida pela troca) | verificado (`--status` → `sim`) | `instalar/trocar-ganchos-vps.sh --status` |
| Monorepo ainda com `CwdChanged` e `FileChanged` em `smart-agent-config/.claude/settings.json` | verificado | `grep -n 'CwdChanged\|FileChanged' /opt/smartcore/ops/smart-core-assistant-v2/smart-agent-config/.claude/settings.json` |
| Motor e plugin na versão 0.5.0 | verificado | `python3 -I python/entrada.py versao` |
| Porte do `hook` para Rust | pendente (D34, D41, D47) | `docs/historico/plano-porte-hook-rust.md` |
| Licença | ausente | `ls LICENSE*` não encontra nada |
| Cópia do plano 49 no monorepo não rastreada | verificado | `git -C /opt/smartcore/ops/smart-core-assistant-v2 status --short smart-agent-config/doc_dev/planejamento/` |

## 3. Unit do Remote Control

- Comando: `claude remote-control --name roteador-claude --spawn=same-dir --capacity 3 --permission-mode bypassPermissions`, como `root`, em `/opt/smartcore/ops/roteador-claude`.
- Limites: `MemoryHigh=1800M`, `MemoryMax=2G`, `OOMScoreAdjust=600`, `Nice=5`,
  `Restart=on-failure` (30 s, no máximo 5 vezes em 10 min).
- Log: `/var/log/claude-rc-roteador.log`.
- `IS_SANDBOX=1` só existe porque o Claude Code recusa o bypass como root sem ela;
  **não cria sandbox nenhuma**.
- **Risco:** quem abrir a sessão remota opera como root neste servidor sem nenhuma
  confirmação. O dono confirmou o bypass em 2026-12-24 (decisão D-RC2 em
  `docs/decisoes.md`; detalhes em `docs/remote-control.md`).
- O `claude-rc.service` (Remote Control do monorepo) **não deve ser alterado**.

## 4. Conectar por SSH e conferir o Remote Control

Pré-requisito zero, no PC do dono:

```bash
ssh root@srv1321059   # use o alias/host já configurado no ~/.ssh/config do PC
```

Não copie IP, senha nem chave para este documento ou para o chat. Se o alias não
existir, configure-o no PC com os dados que o dono já guarda.

Depois de conectado:

```bash
cd /opt/smartcore/ops/roteador-claude
git fetch origin && git status -sb                  # esperado: dev em dia com origin/dev
systemctl status claude-rc-roteador --no-pager      # esperado: active (running)
tail -5 /var/log/claude-rc-roteador.log             # esperado: linha "Connected"
systemctl is-active claude-rc                       # unit do monorepo: só ler, não mexer
```

Se a unit estiver parada com o erro `Workspace not trusted` no log, faça a pendência 1.
Se estiver ativa, falta só conferir no app (pendência 1, verificação).

## 5. Pendências

### 5.1 Confiança da pasta e ativação do Remote Control

- **O quê:** aceitar o diálogo "trust this folder" do Claude Code em
  `/opt/smartcore/ops/roteador-claude` e subir a unit.
- **Estado:** já feito em 2026-12-24 (D-RC3); a unit está ativa (verificado). Resta
  conferir no app.
- **Por quê:** sem a confiança, `claude remote-control` recusa iniciar.
- **Pré-requisito:** sessão SSH como root.
- **Passos (só se o log mostrar `Workspace not trusted`):**
  ```bash
  cd /opt/smartcore/ops/roteador-claude && claude
  # aceitar "Yes, I trust this folder" e sair com /exit
  systemctl restart claude-rc-roteador
  systemctl status claude-rc-roteador --no-pager
  ```
  Se a confiança já estiver aceita, basta o `restart`.
- **Verificação:** a sessão `roteador-claude` aparece no app Claude (aba Code) ou em
  claude.ai/code; o log tem `Connected`.
- **Reversão:** parar `systemctl stop claude-rc-roteador`; desligar de vez
  `systemctl disable --now claude-rc-roteador`.
- **Quem decide:** já decidido pelo dono (D-RC1, D-RC2, D-RC3).

### 5.2 Porte do `hook` para Rust

- **O quê:** levar o subcomando `hook` inteiro para o binário Rust. Hoje o Rust faz
  sozinho `politica`, `status-linha`, `tarefa`, `modo`, `mascarar`, `versao` e a parte do
  gancho sem efeito colateral (kill switch, evento sem nome, evento fora da lista); o
  resto (`hook`, `execucao`, `verificar`, `instalar`, `config`) é repassado ao
  `python/entrada.py` (D34, D47).
- **Por quê:** o aceite "`roteador hook` sem Jev p50 < 10 ms" (D41) só se cumpre com o
  porte; hoje o tempo do gancho é o do Python.
- **Pré-requisito:** nenhum de configuração. **É desenvolvimento, não configuração por
  SSH**: pode ser feito numa sessão do próprio repositório (inclusive pela sessão remota
  `roteador-claude`), em `feature/*`, com paridade verde a cada passo.
- **Passos:** seguir H1 a H7 de `docs/historico/plano-porte-hook-rust.md` (estado da continuidade
  → eventos de continuidade → subagentes → `SessionStart` → classificador com `ureq` →
  `UserPromptSubmit` → `execucao`/`verificar`/`instalar`). Builds Rust só com os limites
  da seção 7.
- **Verificação:** os 62 casos de gancho em Rust puro, sem `ROTEADOR_PYTHON_ENTRADA`;
  `ferramentas/paridade_cli.py` verde; `ferramentas/medir_partida.py` com `hook` sem Jev
  p50 < 10 ms; binário musl < 6 MB; CI verde.
- **Reversão:** enquanto o `hooks/hooks.json` não apontar para o binário, nada muda em
  produção; basta não mesclar.
- **Quem decide:** execução técnica; a troca do `hooks.json` para o binário é parte da
  pendência 3 (aprovação do dono).

### 5.3 Troca dos ganchos no VPS (M5.5)

- **O quê:** tirar os ganchos manuais do `/root/.claude/settings.json` e do projeto
  `smart-agent-config` e habilitar o plugin `roteador`, com o timer da continuidade
  apontando para `python/entrada.py verificar`.
- **Por quê:** é o que põe o roteador novo para trabalhar nas sessões reais do dono.
  **Sem a aprovação explícita do dono, nada muda nas sessões dele**: tudo o que foi feito
  até agora é isolado.
- **Pré-requisitos:**
  1. Aprovação explícita do dono, com hora combinada e sem tarefa ou retomada em curso
     (o script recusa se houver sessão `retomando`).
  2. Porte do `hook` concluído **ou** decisão consciente de trocar com o motor Python (a
     primeira etapa da troca usa o Python; a segunda, com o binário, só depois do porte —
     ver `docs/migracao-vps.md`, "Segunda etapa").
  3. Commit no monorepo (branch na `dev` dele) removendo `CwdChanged` e `FileChanged` de
     `smart-agent-config/.claude/settings.json`, feito logo antes da troca. O script se
     recusa a editar o arquivo rastreado (`--editar-rastreado` só em emergência: deixa o
     espelho sujo e quebra o próximo `git pull --ff-only`).
  4. Confiança das pastas aceita: a do roteador (feita) e a de `smart-agent-config`
     (o `--status` mostra `sim`; o script confere e recusa sem ela).
  5. CI verde no remoto.
- **Passos:**
  ```bash
  cd /opt/smartcore/ops/roteador-claude
  instalar/trocar-ganchos-vps.sh --status     # estado atual
  instalar/trocar-ganchos-vps.sh              # modo seco: mostra o diff, não grava
  instalar/trocar-ganchos-vps.sh --aplicar    # só com a aprovação do dono
  ```
  O `--aplicar` para o timer, liga o kill switch, faz backup com sha256 em
  `~/.claude/roteador-troca-backups/<UTC>-<pid>/`, troca os arquivos, religa o timer e
  desliga o kill switch; erro em qualquer passo restaura o backup.
- **Verificação:** `--status` com 0 ganchos manuais no global e no projeto, plugin
  habilitado e timer com `entrada.py verificar`; numa sessão nova em `smart-agent-config`,
  `/hooks` só com os ganchos do plugin e `/plugin` listando `roteador`; a última linha de
  `.claude/roteador/decisoes.jsonl` com `gancho_ms`, `versao_motor` e `versao_plugin`;
  `systemctl start roteador-continuidade.service` e
  `journalctl -u roteador-continuidade -n 20` sem erro. Lista completa em
  `docs/migracao-vps.md`, "Validação depois da troca".
- **Reversão imediata:**
  ```bash
  touch ~/.claude/roteador-desligado          # kill switch: o motor novo fica mudo na hora
  instalar/trocar-ganchos-vps.sh --reverter   # restaura o último backup byte a byte
  ```
  Depois, abrir uma sessão nova e conferir `/hooks` (ganchos manuais de volta).
- **Quem decide:** o dono. Recomendação: trocar só depois do porte do `hook` e da
  revisão da pendência 8.

### 5.4 Fechar e publicar a `feature/migracao-vps`

- **O quê:** garantir que a branch está na `dev` e publicada.
- **Estado:** concluído — mesclada no merge `eadd75e` (verificado com `git log` e
  `git branch --merged dev`) e a `dev` publicada (verificado: `0 0` contra
  `origin/dev`).
- **Por quê:** o script de troca e o roteiro de migração vivem nela.
- **Pré-requisito:** nenhum.
- **Passos:** só conferir: `git branch --merged dev | grep migracao-vps`.
- **Verificação:** a linha aparece; `git rev-list --left-right --count dev...origin/dev` → `0 0`.
- **Reversão:** não se aplica.
- **Quem decide:** nada a decidir.

### 5.5 CI no GitHub

- **O quê:** confirmar que `.github/workflows/ci.yml` roda no GitHub.
- **Estado:** roda (verificado). Todos os jobs usam `ubuntu-latest` ou `windows-latest`
  (hospedados pelo GitHub), **não** o runner self-hosted do servidor; não há risco de
  ficar pendente nem de consumir RAM daqui. A execução da `feature/migracao-vps` passou
  nos 7 jobs, incluindo os binários musl e Windows (artefatos `roteador-<alvo>`).
- **Por quê:** os builds musl e Windows só existem pelo CI; o servidor não deve compilar
  sem limites.
- **Pré-requisito:** nenhum.
- **Passos:** `gh run list -R pwlimaverde/roteador-claude -L 5` e, se alguma falhar,
  `gh run view <id> -R pwlimaverde/roteador-claude --log-failed`.
- **Verificação:** última execução da `dev` em `success`.
- **Reversão:** não se aplica. Se um dia alguém trocar um job para `self-hosted`, volte
  para `ubuntu-latest`: o runner do servidor é do monorepo e compartilha a RAM da prod.
- **Quem decide:** nada a decidir.

### 5.6 Cópia do plano 49 no monorepo

- **O quê:** o arquivo não rastreado
  `smart-agent-config/doc_dev/planejamento/49-plano-roteador-modular.md` no monorepo.
  A versão canônica está em `docs/planejamento/49-plano-roteador-modular.md` deste
  repositório.
- **Por quê:** arquivo solto no espelho do monorepo pode bloquear um `git pull` futuro
  que traga um arquivo com o mesmo nome.
- **Pré-requisito:** decisão do dono.
- **Opções:** (a) **recomendada:** commit no monorepo, em `feature/*` → `dev`, de um
  arquivo curto que aponte para o repositório do roteador (o planejamento do monorepo
  segue numerado e o conteúdo não fica duplicado); (b) commit da cópia integral;
  (c) apagar a cópia local.
- **Passos (opção a):** no monorepo, branch a partir da `dev`, substituir o conteúdo
  pelo ponteiro, commit `docs:` em pt-br, merge `--no-ff`, push.
- **Verificação:** `git status --short` do monorepo sem o arquivo como `??`.
- **Reversão:** `git revert` do commit no monorepo.
- **Quem decide:** o dono.

### 5.7 Licença

- **O quê:** o repositório não tem `LICENSE` (o `claude plugin validate --strict` passa,
  mas o diretório oficial de plugins pede licença).
- **Opções:** (a) **recomendada enquanto for privado:** nenhuma licença aberta e um
  aviso "todos os direitos reservados" no README; (b) MIT, se for publicar o plugin;
  (c) Apache-2.0, se quiser cláusula de patentes.
- **Pré-requisito:** decisão do dono.
- **Passos:** criar `LICENSE`, campo `license` em `.claude-plugin/plugin.json`, linha no
  README; feature → `dev`.
- **Verificação:** `claude plugin validate --strict .` sem aviso de licença.
- **Reversão:** `git revert`.
- **Quem decide:** o dono.

### 5.8 Revisão única antes da primeira tag

- **O quê:** uma passada de revisão (skill `code-review`) no repositório inteiro antes
  de abrir `release/0.5.0` (ou a versão escolhida) e criar a primeira tag `vX.Y.Z`.
- **Por quê:** cada fase teve revisão do próprio diff; ninguém olhou o conjunto.
- **Pré-requisito:** idealmente depois do porte do `hook`.
- **Passos:** revisar, corrigir em `feature/*`, CI verde, depois `release/X.Y.Z` →
  `main` + tag, conforme `docs/gitflow.md`.
- **Verificação:** achados corrigidos registrados em `docs/checklist.md`.
- **Reversão:** não se aplica.
- **Quem decide:** o dono decide quando sai a primeira versão. **A sessão SSH não cria
  tag.**

### 5.9 Aposentadoria do Python (M5.6)

- **O quê:** remover o motor Python e as cascas de compatibilidade.
- **Por quê:** fim do plano 49; um único motor.
- **Pré-requisitos:** porte do `hook` (5.2), troca dos ganchos (5.3) com o binário,
  duas semanas de observação e o segundo projeto real.
- **Passos:** **não fazer agora.**
- **Verificação / reversão:** definidas quando os pré-requisitos estiverem cumpridos.
- **Quem decide:** o dono.

### 5.10 Verificações de segurança

- **O quê:** garantir que nada privado está versionado.
- **Passos e verificação:**
  ```bash
  cd /opt/smartcore/ops/roteador-claude
  git ls-files | grep -E 'jsonl|sessoes|tarefas|execucao/|modo|status.txt|\.env'
  # esperado: só código e corpus/exemplos.jsonl. Em 2026-12-24 saíram
  # commands/tarefas.md, corpus/exemplos.jsonl, hooks/tarefas.py,
  # modelos/legado/tarefas.md, python/roteador_motor/nucleo/tarefas.py e
  # rust/nucleo/src/tarefas.rs (todos código ou documentação).
  git grep -nE 'sk-[A-Za-z0-9_-]{20,}|ghp_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}'
  # esperado: vazio (verificado em 2026-12-24).
  ```
  Um `git grep 'sk-'` sem tamanho mínimo casa com `task-notification` (falso
  positivo), por isso a expressão acima exige um sufixo longo.
- **Reversão:** se aparecer segredo, revogar o segredo primeiro; reescrever histórico
  publicado só com pedido do dono.
- **Quem decide:** o dono, se algo aparecer.

## 6. Riscos

- **Bypass = root sem confirmação.** A sessão remota `roteador-claude` e a própria
  sessão SSH podem ler segredos, parar containers, apagar arquivos e fazer push com a
  conta do `gh`. Mitigação: 2FA na conta Claude, não compartilhar a sessão e
  `systemctl stop claude-rc-roteador` para suspender o acesso remoto.
- **Troca de ganchos afeta sessões reais.** O M5.5 muda o `/root/.claude/settings.json`
  e o projeto `smart-agent-config`, usados por todas as sessões do dono neste servidor,
  inclusive o `claude-rc` do monorepo e as retomadas do timer. Só com aprovação; kill
  switch e `--reverter` prontos antes de começar.
- **CI self-hosted.** O `ci.yml` do roteador usa runners do GitHub. Não mude para
  `self-hosted`: o runner do servidor (`gh-runner`) é do monorepo, faz deploy e divide
  CPU e RAM com a prod.
- **RAM e CPU.** 2 vCPU e 7,8 GB de RAM; 50 containers ativos na máquina (prod, dev,
  observabilidade, borda, Evolution e outros). Um `cargo build` sem limite derruba a
  stack. A unit do roteador tem teto de 2 GB e `oom_score_adj` 600 (cai antes da
  observabilidade e da prod).

## 7. Regras para a sessão SSH

- Não tocar no `claude-rc.service` do monorepo.
- Não tocar em containers, em `/opt/smartcore/prod`, em `/opt/smartcore/dev` nem em
  `/root/.claude/settings.json` (este último só pelo script de troca, com aprovação).
- Não fazer deploy, tag, PR de produção nem `push --force`.
- Builds Rust só assim:
  ```bash
  systemd-run --scope -p MemoryMax=2G -p CPUQuota=100% nice -n 19 ionice -c3 \
    cargo build --release --manifest-path rust/Cargo.toml
  ```
- Não gravar segredos em arquivo versionado, em log nem no chat (não imprimir
  `/root/.config/gh/hosts.yml` nem `/root/.claude.json`).
- Mudanças no repositório: `feature/*` a partir da `dev`, commit em pt-br sem menção a
  ferramenta ou modelo, merge `--no-ff` na `dev`, `git push origin dev` sem forçar.

## 8. Checklist final

- [ ] Conectar por SSH com o host configurado no PC
- [ ] `git fetch` e conferir `dev` em dia com `origin/dev`
- [ ] Conferir `claude-rc-roteador` ativo e a sessão `roteador-claude` no app
- [ ] Conferir a última execução do CI em `success`
- [ ] Rodar as verificações de segurança (5.10)
- [ ] Planejar o porte do `hook` (H1 a H7) numa sessão de desenvolvimento
- [ ] Dono: decidir a cópia do plano 49 no monorepo (recomendado: ponteiro)
- [ ] Dono: escolher a licença (recomendado: nenhuma aberta enquanto privado)
- [ ] Dono: aprovar a troca dos ganchos (M5.5), com hora marcada
- [ ] Antes da troca: commit no monorepo sem `CwdChanged`/`FileChanged`, modo seco revisado
- [ ] Depois da troca: validação completa de `docs/migracao-vps.md`
- [ ] Revisão única do repositório antes da primeira tag
- [ ] M5.6 só depois do porte, da troca com o binário e de duas semanas de observação

## 9. Referências

- `docs/remote-control.md` — Remote Control, limites e risco do bypass
- `ops/claude-rc-roteador.service.example` — cópia da unit
- `docs/decisoes.md` — D34, D41, D47, D-RC1, D-RC2, D-RC3
- `docs/checklist.md` — estado de cada fase do plano 49
- `docs/historico/plano-porte-hook-rust.md` — porte do `hook` (H1 a H7)
- `docs/migracao-vps.md` — roteiro da troca, validação e reversão
- `docs/historico/ganchos-registrados.md` — ganchos e caminho único
- `instalar/trocar-ganchos-vps.sh`, `instalar/trocar_ganchos_vps.py` — script de troca
- `docs/gitflow.md` — fluxo de branches
- `docs/planejamento/49-plano-roteador-modular.md` — plano canônico
- `.github/workflows/ci.yml` — CI
- `README.md`, `CHANGELOG.md`
