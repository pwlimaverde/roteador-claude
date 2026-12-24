#!/usr/bin/env bash
# Troca dos ganchos do VPS para o plugin (plano 49, 4.7/M5.5). Modo seco por padrão.
# Uso e passos: instalar/trocar_ganchos_vps.py (ou --help). Roteiro: docs/migracao-vps.md.
set -euo pipefail
exec python3 -I "$(dirname "$(realpath "${BASH_SOURCE[0]}")")/trocar_ganchos_vps.py" "$@"
