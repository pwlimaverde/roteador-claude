# Plugin no VPS: estado, conferência e reversão

A troca dos ganchos manuais pelo plugin foi aplicada em 2026-12-24. O roteiro original está em
`docs/historico/migracao-vps.md`.

## Como está ligado

| Peça | Onde |
|---|---|
| Plugin `roteador@roteador-claude` | Habilitado no `settings.local.json` de `smart-agent-config` e no `.claude/settings.json` deste repositório |
| Origem do plugin | Marketplace do tipo `directory`: o Claude Code lê **esta pasta ao vivo**, não uma cópia |
| Binário | `bin/roteador` (fora do git) |
| Linha de status | `bin/roteador status-linha`, no mesmo `settings.local.json` |
| Regras do projeto | `.claude/roteador/regras.md` de cada projeto |
| Timer `roteador-continuidade` | Ainda no script antigo do monorepo; a troca para `bin/roteador verificar` é a etapa M5.6, que depende do dono |

Como a pasta é lida ao vivo, `git switch`, `git pull` ou editar `hooks/` aqui muda os ganchos
das próximas sessões do monorepo.

## Trocar o binário

```bash
cd rust && systemd-run --scope -p MemoryMax=2G -p CPUQuota=100% nice -n 19 cargo build --release && cd ..
rust/target/release/roteador-ferramentas corpus conferir   # 100/100
cp -p bin/roteador bin/roteador.anterior
cp rust/target/release/roteador bin/.novo && mv -f bin/.novo bin/roteador   # atômico
```

Voltar: `cp -p bin/roteador.anterior bin/.novo && mv -f bin/.novo bin/roteador`.

## Conferir

```bash
rust/target/release/roteador-ferramentas troca --status
CLAUDE_PROJECT_DIR=<projeto> bin/roteador validar    # avisa se o projeto está sem regras
```

## Desligar e reverter

```bash
touch ~/.claude/roteador-desligado                                    # na hora, sem reverter nada
rust/target/release/roteador-ferramentas troca --reverter [<backup>]  # volta aos ganchos manuais
```

O `--reverter` confere o sha256 de todas as cópias antes de gravar, recusa arquivo alterado depois
da troca (`--forcar` passa por cima) e, no `settings.local.json`, volta só as chaves da troca. Ele
religa os scripts do monorepo, que continuam lá até o M5.6.
