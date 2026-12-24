# Remote Control do roteador-claude no VPS

Sessão do Claude Code servida a partir de `/opt/smartcore/ops/roteador-claude`, para
continuar o desenvolvimento e as correções deste repositório pelo app Claude (aba
**Code**) no celular ou por <https://claude.ai/code> no navegador.

## O que é

| Item | Valor |
|---|---|
| Unit | `/etc/systemd/system/claude-rc-roteador.service` (fora do git) |
| Cópia de referência | `ops/claude-rc-roteador.service.example` (sem segredos) |
| Comando | `claude remote-control --name roteador-claude --spawn=same-dir --capacity 3 --permission-mode bypassPermissions` |
| Diretório | `/opt/smartcore/ops/roteador-claude` |
| Usuário | `root` (mesmo login do Claude Code da unit do monorepo) |
| Nome na lista de sessões | `roteador-claude` (as criadas sob demanda levam o prefixo `roteador`) |
| Log | `/var/log/claude-rc-roteador.log` |
| Reinício | `Restart=on-failure`, 30 s de espera, no máximo 5 vezes em 10 min |
| Memória | `MemoryHigh=1800M`, `MemoryMax=2G`, `OOMScoreAdjust=600`, `Nice=5` |

É uma unit **separada** do `claude-rc.service` (Remote Control do monorepo, nome
`smartcore-vps`), que não foi alterado. As duas podem rodar juntas.

### Por que esses limites

- Pela decisão D1 do monorepo, o kernel mata primeiro o que tem `oom_score_adj` maior:
  prod 0, observabilidade 300, dev 900. Esta é ferramenta de desenvolvimento, então
  fica em 600: cai antes da observabilidade e da prod, depois da stack dev.
- Cada sessão do Claude Code ocupa ~250 MB; a do monorepo chegou a 2,6 GB de pico com
  várias sessões. `--capacity 3` e `MemoryMax=2G` mantêm esta abaixo disso. Se o teto
  for atingido, só esta unit sofre.
- `Restart=on-failure` (e não `always`): se o login expirar ou a pasta deixar de ser
  confiável, o processo sai com erro, tenta 5 vezes e para, em vez de girar em laço.
- `bypassPermissions` com `IS_SANDBOX=1` segue o padrão da unit do monorepo e foi
  **confirmado pelo dono em 2026-12-24** ("precisa ser bypass mesmo"; decisão D-RC2):
  as sessões remotas servem para desenvolver e corrigir sem parar a cada comando. A
  variável não cria sandbox.

### Risco do modo bypass

Quem abrir uma sessão **roteador-claude** opera como **root neste servidor de
produção, sem nenhuma confirmação**: pode ler segredos (`/root/.claude.json`, arquivos
`.env`), parar containers, apagar arquivos e fazer push com a conta do `gh`. A
pasta de trabalho é o roteador, mas nada impede o acesso ao resto da máquina. Por
isso:

- o acesso depende só da conta Claude do dono: proteja-a com 2FA e não compartilhe a
  sessão;
- as regras do servidor (`/root/.claude/CLAUDE.md`) continuam valendo como instrução,
  não como trava;
- para suspender o acesso remoto a qualquer momento: `systemctl stop claude-rc-roteador`
  (ou `disable --now` para não voltar no boot).

## Primeira ativação (uma vez, pelo dono)

Na criação, o comando recusou iniciar com:

```
Error: Workspace not trusted. Please run `claude` in /opt/smartcore/ops/roteador-claude first to review and accept the workspace trust dialog.
```

Em 2026-12-24, por autorização explícita do dono nesta conversa (pelo celular), o
diálogo foi aceito pelo próprio Claude Code num pseudo-terminal (opção "Yes, I trust
this folder"), sem editar o `~/.claude.json` (D-RC3). Depois do `restart` a unit ficou
ativa e o log mostrou `Serving /opt/smartcore/ops/roteador-claude` e `Connected`.

Se for preciso refazer (por exemplo, depois de mover a pasta), por SSH no servidor:

```bash
cd /opt/smartcore/ops/roteador-claude
claude            # aceite o diálogo "trust this folder" e saia com /exit
systemctl restart claude-rc-roteador
systemctl status claude-rc-roteador --no-pager
tail -20 /var/log/claude-rc-roteador.log
```

A unit já está habilitada (`enabled`), então sobe sozinha também após reinício da
máquina.

## Como se conectar (celular ou navegador)

1. Abra o app Claude no celular (aba **Code**) ou <https://claude.ai/code>, com a
   mesma conta usada no login do Claude Code do servidor.
2. Na lista de sessões, escolha **roteador-claude**. O log da unit
   (`/var/log/claude-rc-roteador.log`) mostra, a cada subida, o link do ambiente
   (`https://claude.ai/code?environment=...`) e o da sessão pré-criada
   (`https://claude.ai/code/session_...`).
3. Converse normalmente: os comandos rodam no servidor, dentro de
   `/opt/smartcore/ops/roteador-claude`. Para outra sessão em paralelo, crie uma nova
   no mesmo ambiente (até 3 ao mesmo tempo).

A sessão remota trabalha no mesmo diretório (`--spawn=same-dir`): não rode outro
agente na mesma pasta ao mesmo tempo, para não disputar branch e arquivos.

Regras do repositório continuam valendo nas sessões remotas: gitflow (`feature/*` a
partir da `dev`, `--no-ff`), commits em pt-br, builds Rust só com limite de recursos
(`docs/checklist.md`, fase 5) e nada de deploy, tag ou release.

## Operação

```bash
systemctl status claude-rc-roteador --no-pager      # estado
journalctl -u claude-rc-roteador -n 50 --no-pager   # eventos do systemd
tail -50 /var/log/claude-rc-roteador.log            # saída do Claude Code
systemctl show claude-rc-roteador -p MemoryCurrent,MemoryPeak,MemoryMax

systemctl stop claude-rc-roteador                   # parar agora
systemctl disable --now claude-rc-roteador          # parar e não subir no boot
systemctl enable --now claude-rc-roteador           # religar
systemctl reset-failed claude-rc-roteador           # após 5 falhas seguidas
```

Para mudar a unit: edite `ops/claude-rc-roteador.service.example` no repositório,
copie para `/etc/systemd/system/claude-rc-roteador.service`, rode
`systemctl daemon-reload` e `systemctl restart claude-rc-roteador`.

Para remover de vez:

```bash
systemctl disable --now claude-rc-roteador
rm /etc/systemd/system/claude-rc-roteador.service
systemctl daemon-reload
```
