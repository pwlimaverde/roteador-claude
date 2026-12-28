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
| Timer `roteador-continuidade` | `bin/roteador verificar`, por drop-in do systemd (`ops/roteador-continuidade.service.d.conf`), desde 2026-12-25 |

Como a pasta é lida ao vivo, `git switch`, `git pull` ou editar `hooks/` aqui muda os ganchos
das próximas sessões do monorepo.

## Chave do classificador

`/root/.claude/roteador/.env` (600), para todos os projetos do servidor. O
`TYPESAFE_API_KEY` do `settings.json` continua lá para os outros plugins que o usam.

## Timer da continuidade

```bash
install -D -m 644 ops/roteador-continuidade.service.d.conf \
  /etc/systemd/system/roteador-continuidade.service.d/10-motor-rust.conf
systemctl daemon-reload && systemctl start roteador-continuidade.service
```

O drop-in sobrevive ao `instalar-vps.sh` do monorepo, que regrava só a unit. Reverter: apagar o
drop-in e rodar `systemctl daemon-reload`.

## Trocar o binário

```bash
# Nada compila na VPS: o binário vem do pacote publicado pelo CI.
d="$(mktemp -d)" && gh release download vX.Y.Z -R pwlimaverde/roteador-claude -D "$d"
(cd "$d" && sha256sum -c SHA256SUMS && tar xzf roteador-*-x86_64-unknown-linux-musl.tar.gz)
cp -p bin/roteador bin/roteador.anterior
install -m 755 "$d"/roteador-*-linux-musl/bin/roteador bin/.novo && mv -f bin/.novo bin/roteador   # atômico
bin/roteador versao && bin/roteador validar
```

Voltar: `cp -p bin/roteador.anterior bin/.novo && mv -f bin/.novo bin/roteador`.

## Conferir

```bash
roteador-ferramentas troca --status    # ferramenta de desenvolvimento, fora do pacote: gere no PC e copie
CLAUDE_PROJECT_DIR=<projeto> bin/roteador validar    # avisa se o projeto está sem regras
```

## Desligar e reverter

```bash
touch ~/.claude/roteador-desligado                                    # na hora, sem reverter nada
roteador-ferramentas troca --reverter [<backup>]  # volta aos ganchos manuais
```

O `--reverter` confere o sha256 de todas as cópias antes de gravar, recusa arquivo alterado depois
da troca (`--forcar` passa por cima) e, no `settings.local.json`, volta só as chaves da troca. Ele
religa os scripts do monorepo, que continuam lá porque o vigia dos serviços e o PC Windows ainda
usam o `continuidade.py`.
