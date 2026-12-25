#!/bin/sh
# Lançador dos ganchos do plugin: acha o binário do motor e entrega o evento (stdin) a ele.
# Uso: sh roteador.sh <evento>
#
# Sem binário que rode nesta máquina, sai com 0 (nunca derruba a sessão) e, só no início da
# sessão, avisa o usuário por `systemMessage`: o stderr de um gancho que sai com 0 não aparece.
raiz=${CLAUDE_PLUGIN_ROOT:-$(cd "$(dirname "$0")/.." && pwd)}
for bin in "$raiz/bin/roteador" "$raiz/bin/roteador.exe"; do
  # `versao` prova que o arquivo executa aqui (arquitetura e libc), não só que existe.
  if [ -f "$bin" ] && "$bin" versao >/dev/null 2>&1; then
    exec "$bin" hook
  fi
done
if [ "$1" = SessionStart ]; then
  printf '%s' '{"systemMessage":"roteador: inativo, porque bin/roteador falta no plugin ou não roda nesta máquina. Gere com `cargo build --release --manifest-path rust/Cargo.toml` e copie para bin/."}'
fi
exit 0
