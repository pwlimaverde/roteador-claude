# Migração do VPS para o plugin (plano 49, 4.7 e M5.5)

**Estado: preparada, NÃO executada.** A troca mexe nos ganchos que atendem as sessões
reais do dono, por isso só acontece com aprovação dele. Este roteiro e o script
`instalar/trocar-ganchos-vps.sh` deixam tudo pronto, e a reversão leva menos de 1 minuto.

## O que muda

| Hoje (manual) | Depois (plugin) |
|---|---|
| 6 ganchos no settings global (`~/.claude/settings.json`) chamando `smart-agent-config/.claude/hooks/roteador.py` e `continuidade.py` | Nenhum gancho do roteador no settings global |
| 2 ganchos no settings do projeto (`CwdChanged` e `FileChanged`, arquivo rastreado no git do monorepo) e `statusLine` com dois `cat` | Os 2 ganchos saem do `settings.json` do projeto **por commit no monorepo**; o plugin `roteador@roteador-claude` (marketplace local = este repositório) e o `statusLine` = `entrada.py status-linha` vão para o `settings.local.json` do projeto (ignorado pelo git, próprio da máquina, com precedência sobre o `settings.json`) |
| Timer `roteador-continuidade.service` rodando `continuidade.py --verificar` | O mesmo timer rodando `entrada.py verificar`, com `CLAUDE_PROJECT_DIR` e `KillMode=process` (D11) |
| A continuidade vale em todo projeto (gancho global) | A continuidade vale só nos projetos que habilitam o plugin (efeito esperado no plano, 4.7) |

O estado não muda de lugar: `smart-agent-config/.claude/roteador/` (estado do projeto,
com a configuração v1 lida e normalizada em memória, D27) e
`~/.claude/roteador-continuidade/` (continuidade, D28).

## Antes de trocar

- [ ] Aprovação do dono, com hora combinada, sem tarefa em andamento nem retomada em curso
      (o script recusa se houver sessão `retomando`).
- [ ] Repositório do roteador atualizado na `dev` aprovada; `python3 -I python/entrada.py versao` responde.
- [ ] CI verde no remoto (Python, plugin `validate --strict`, corpus, paridade).
- [ ] Pasta `smart-agent-config` confiável no Claude Code (`hasTrustDialogAccepted` no
      `~/.claude.json`; o script confere e recusa sem ela): o `extraKnownMarketplaces`
      do projeto só vale depois do diálogo de confiança, e o `claude -p` das retomadas
      só carrega o plugin em pasta já confiável.
- [ ] **Commit no monorepo** (PR na `dev` dele) tirando os ganchos `CwdChanged` e
      `FileChanged` de `smart-agent-config/.claude/settings.json`, feito logo antes da
      troca. Sem isso o script recusa: editar o arquivo rastreado deixaria o espelho
      sujo e o próximo `git pull --ff-only` falharia (`--editar-rastreado` força, só em
      emergência). Nesta etapa o monorepo não pode mudar, por isso fica como pendência.
- [ ] Modo seco revisado:

```bash
instalar/trocar-ganchos-vps.sh            # mostra o diff dos 3 arquivos; não grava nada
instalar/trocar-ganchos-vps.sh --status   # ganchos manuais, plugin, timer, kill switch, backups
```

O diff esconde os valores de `env` do settings e as variáveis de unit com nome de segredo.

## Troca

```bash
instalar/trocar-ganchos-vps.sh --aplicar
```

Ordem interna (cada passo no script): confere o plugin, a confiança da pasta e o
`settings.json` rastreado → para o `roteador-continuidade.timer` (recusa se uma
verificação estiver rodando) e confere de novo que nenhuma sessão está `retomando` →
liga o kill switch (`~/.claude/roteador-desligado`) → backup com sha256 antes e depois,
modo e dono em `~/.claude/roteador-troca-backups/<UTC>-<pid>/` (modo 600) → tira os
ganchos manuais do global (**antes** de habilitar o plugin, para não haver gancho
duplicado) → `settings.local.json` do projeto → unit do timer (só o primeiro `ExecStart`)
→ `daemon-reload` e timer de volta → desliga o kill switch. Erro em qualquer passo
restaura o backup na hora; se a própria restauração falhar, o kill switch fica ligado e
a mensagem diz de onde restaurar.

## Validação depois da troca

- [ ] `instalar/trocar-ganchos-vps.sh --status`: global com 0 ganchos manuais; projeto com
      0 ganchos manuais e plugin habilitado; timer com `entrada.py verificar`.
- [ ] Sessão nova em `smart-agent-config`: `/hooks` mostra só os ganchos do plugin (nenhum
      manual, nenhum duplicado) e `/plugin` lista `roteador` sem erro.
- [ ] O `SessionStart` injeta o bloco de regras (início da sessão).
- [ ] Linha de status por sessão (`[VPS]   roteador: …` e, embaixo, a da continuidade).
- [ ] Uma mensagem comum: a última linha de `.claude/roteador/decisoes.jsonl` tem
      `gancho_ms`, `versao_motor` e `versao_plugin` (aceite da fase 4) e uma tarefa `T-…`.
- [ ] `/tarefas` lista a tarefa; `@T-…` retoma a tarefa.
- [ ] Subagente despachado aparece ligado à tarefa (`PostToolUse`/`SubagentStop`).
- [ ] Timer: `systemctl start roteador-continuidade.service` e
      `journalctl -u roteador-continuidade -n 20` sem erro; `--status` do verificador
      (`python3 -I python/entrada.py verificar --seco`) coerente.
- [ ] Uma semana de observação (M5.5): sem gancho mudo, sem sessão parada sem retomada,
      `gancho_ms` p95 dentro do orçamento (`timeout` do `hooks.json`).

## Reversão

```bash
touch ~/.claude/roteador-desligado                 # kill switch: o motor novo fica mudo na hora
instalar/trocar-ganchos-vps.sh --reverter          # restaura o último backup (byte a byte, com sha256)
instalar/trocar-ganchos-vps.sh --reverter <pasta>  # um backup específico
```

O `--reverter` confere todas as cópias antes de tocar em qualquer arquivo. O
`settings.local.json` volta só nas chaves que a troca pôs (o Claude Code grava ali as
permissões aprovadas, que ficam). Os outros arquivos voltam byte a byte, e a reversão
recusa um arquivo que mudou depois da troca (para não perder, em silêncio, uma
edição feita depois; `--forcar` restaura assim mesmo). Ele para e religa o timer, roda
`systemctl daemon-reload` e apaga o kill switch. Depois, abra
uma sessão nova e confira `/hooks` (os ganchos manuais de volta). O kill switch também
vale por variável (`ROTEADOR_DESLIGADO=1`) e para o verificador do timer.

## Segunda etapa (M5.5 com o motor Rust)

O porte do `hook` para Rust está feito (`docs/historico/plano-porte-hook-rust.md`: paridade 100/100
e p50 de 5,9 ms). Falta, com aprovação do dono: o `hooks/hooks.json` passa a chamar
`${CLAUDE_PLUGIN_ROOT}/bin/roteador hook`, uma semana no VPS e depois na máquina local.
O timer da continuidade pode seguir com `entrada.py verificar` (ainda em Python) nessa
semana; o binário também atende `roteador verificar` repassando ao Python.

## Testado

- `hooks/test_migracao.py` (26 testes): kill switch no gancho e no verificador;
  transformações dos settings e da unit (inclusive unit com vários `ExecStart`); modo
  seco sem gravação; aplicar + reverter byte a byte; idempotência; recusa com retomada
  em curso, com pasta não confiável e com `settings.json` rastreado; erro no meio
  restaura o backup; falha no backup não deixa o kill switch ligado; reversão recusa
  arquivo mudado depois e não toca em nada com cópia corrompida; settings só com outra
  formatação não é regravado; `settings.local.json` revertido só nas chaves da troca
  (permissões gravadas depois ficam); kill switch ligado antes da troca continua ligado
  depois da reversão; backup mais recente pelo instante; `.claude.json` malformado e
  `.git` quebrado não derrubam nem enganam; diff sem segredo.
- Modo seco, `--aplicar`, `--status` e `--reverter` sobre **cópias** dos três arquivos
  reais (num `CLAUDE_CONFIG_DIR` temporário, projeto sem git, `--sem-recarregar`): 6
  ganchos manuais saem do global e 2 do projeto, o `settings.local.json` é criado com o
  plugin, e a reversão devolve os três arquivos com o mesmo sha256 e apaga o
  `settings.local.json` criado. Nenhum arquivo real foi tocado e o `systemctl` não foi
  chamado.
