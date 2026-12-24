# Migração do VPS para o plugin (plano 49, 4.7 e M5.5)

**Estado: preparada, NÃO executada.** A troca mexe nos ganchos que atendem as sessões
reais do dono, por isso só acontece com aprovação dele. Este roteiro e o script
`instalar/trocar-ganchos-vps.sh` deixam tudo pronto, e a reversão leva menos de 1 minuto.

## O que muda

| Hoje (manual) | Depois (plugin) |
|---|---|
| 6 ganchos no settings global (`~/.claude/settings.json`) chamando `smart-agent-config/.claude/hooks/roteador.py` e `continuidade.py` | Nenhum gancho do roteador no settings global |
| 2 ganchos no settings do projeto (`CwdChanged` e `FileChanged`) e `statusLine` com dois `cat` | Plugin `roteador@roteador-claude` habilitado no settings do projeto (marketplace local = este repositório); `statusLine` = `entrada.py status-linha` |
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
- [ ] Pasta `smart-agent-config` confiável no Claude Code: o `extraKnownMarketplaces` do
      projeto só vale depois do diálogo de confiança (e o `claude -p` das retomadas só
      carrega o plugin em pasta já confiável).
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

Ordem interna (cada passo no script): confere o plugin → liga o kill switch
(`~/.claude/roteador-desligado`) → backup com sha256 em
`~/.claude/roteador-troca-backups/<UTC>/` (modo 600) → tira os ganchos manuais do global
(**antes** de habilitar o plugin, para não haver gancho duplicado) → settings do projeto →
unit do timer + `systemctl daemon-reload` → desliga o kill switch. Erro em qualquer
passo restaura o backup na hora.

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

O `--reverter` também roda `systemctl daemon-reload` e apaga o kill switch. Depois, abra
uma sessão nova e confira `/hooks` (os ganchos manuais de volta). O kill switch também
vale por variável (`ROTEADOR_DESLIGADO=1`) e para o verificador do timer.

## Segunda etapa (M5.5 com o motor Rust)

Só depois do porte do `hook` para Rust (pendência da fase 5): o `hooks/hooks.json` passa
a chamar `${CLAUDE_PLUGIN_ROOT}/bin/roteador hook`, uma semana no VPS e depois na máquina
local. Até lá o binário serve `tarefa`, `modo`, `status-linha` e `politica` e delega o
`hook` ao Python, então trocar o `hooks.json` agora não traria ganho de tempo.

## Testado

- `hooks/test_migracao.py` (14 testes): kill switch no gancho e no verificador;
  transformações dos settings e da unit; modo seco sem gravação; aplicar + reverter
  byte a byte; idempotência; recusa com retomada em curso; erro no meio restaura o
  backup; diff sem segredo.
- Modo seco, `--aplicar`, `--status`, segundo `--aplicar` e `--reverter` sobre **cópias**
  dos três arquivos reais num `CLAUDE_CONFIG_DIR` temporário, com `--sem-recarregar`:
  6 ganchos manuais saem do global e 2 do projeto, o plugin é habilitado, e a reversão
  devolve os três arquivos com o mesmo sha256. Nenhum arquivo real foi tocado.
