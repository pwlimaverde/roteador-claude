#!/usr/bin/env bash
# Simulação do segundo projeto (plano 49, fase 6): instala o roteador num projeto novo,
# sem dotcontext (catálogo só de `.claude/`), e roteia e retoma uma tarefa, tudo num
# diretório temporário fora do repositório, sem rede e sem classificador real
# (`ROTEADOR_CLASSIFICADOR=gravado`).
#
#   bash ferramentas/simular_segundo_projeto.sh [binario-rust]
#
# Com o binário Rust, os comandos de tarefa, modo e status-linha também rodam por ele.
# O diretório temporário é apagado no fim (ROTEADOR_SIM_MANTER=1 para inspecionar).
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RUST="${1:-}"
ANTES="$(git -C "$REPO" status --porcelain)"
BASE="$(mktemp -d "${TMPDIR:-/tmp}/roteador-sim-XXXXXX")"
case "$BASE" in "$REPO"/*) echo "o diretório temporário não pode ficar dentro do repositório" >&2; exit 1 ;; esac
[ "${ROTEADOR_SIM_MANTER:-0}" = 1 ] || trap 'rm -rf "$BASE"' EXIT

PROJ="$BASE/meu-app"
mkdir -p "$PROJ/.claude/skills/revisar-codigo" "$PROJ/.claude/agents" "$BASE/home" "$BASE/claude"

# Projeto novo, com git e um catálogo mínimo em `.claude/` (sem dotcontext).
git -C "$PROJ" init -q
cat > "$PROJ/.claude/skills/revisar-codigo/SKILL.md" <<'EOF'
---
name: revisar-codigo
description: Revisão de código antes do merge, procurando defeitos de correção.
---
Revise o diff e liste os defeitos.
EOF
cat > "$PROJ/.claude/agents/backend.md" <<'EOF'
---
name: backend
description: Implementa e corrige o servidor (API, banco, filas).
---
Especialista de backend.
EOF

# Ambiente isolado: nada do estado real da máquina é lido ou gravado.
export HOME="$BASE/home" CLAUDE_CONFIG_DIR="$BASE/claude" CLAUDE_PROJECT_DIR="$PROJ"
export ROTEADOR_CONTINUIDADE_DIR="$BASE/continuidade" ROTEADOR_MACHINE="SIM"
export ROTEADOR_CLASSIFICADOR=gravado ROTEADOR_RESPOSTAS="$BASE/respostas.json"
export ROTEADOR_CONTINUIDADE_CLAUDE="$BASE/claude-inexistente"
unset ROTEADOR_HOME ROTEADOR_ESTADO ROTEADOR_CONFIG ROTEADOR_CATALOGO ROTEADOR_RAIZ ROTEADOR_PYTHON TYPESAFE_API_KEY || true
PY=(python3 -I "$REPO/python/entrada.py")
if [ -n "$RUST" ]; then
  export ROTEADOR_PYTHON_ENTRADA="$REPO/python/entrada.py"
  CLI=("$RUST")
else
  CLI=("${PY[@]}")
fi

passo() { printf '\n== %s\n' "$*"; }
falha() { echo "FALHOU: $*" >&2; exit 1; }
# O Claude Code sempre manda `cwd` na entrada dos ganchos; acrescenta-o a cada evento.
gancho() {
  python3 -I -c 'import json,sys; d=json.load(sys.stdin); d.setdefault("cwd", sys.argv[1]); print(json.dumps(d))' "$PROJ" \
    | (cd "$PROJ" && "${CLI[@]}" hook)
}
json() { python3 -I -c "import json,sys; d=json.load(open(sys.argv[1])); print(eval(sys.argv[2], {'d': d}))" "$@"; }

passo "1. instalar"
"${PY[@]}" instalar --projeto "$PROJ" --agendador systemd --destino-agendador "$BASE/units" | sed 's|'"$BASE"'|<tmp>|g'
EST="$PROJ/.claude/roteador"
for f in config.json regras.md; do [ -f "$EST/$f" ] || falha "faltou $f"; done
[ -f "$EST/.gitignore" ] || falha "faltou .claude/roteador/.gitignore"
ls "$BASE/units" | sed 's/^/   unit: /'
echo "   fontes do catálogo: $(json "$EST/config.json" "d['catalogo']['fontes']")"

passo "2. início de sessão (regras injetadas)"
echo '{"hook_event_name":"SessionStart","session_id":"s1","source":"startup"}' | gancho > "$BASE/saida1.json"
grep -q 'regras do projeto' "$BASE/saida1.json" || falha "SessionStart sem regras"
echo "   additionalContext com as regras do projeto: ok"

passo "3. primeira mensagem: tarefa nova, roteada"
"${CLI[@]}" modo on > /dev/null
cat > "$ROTEADOR_RESPOSTAS" <<'EOF'
{"respostas": {"nivel": {"choice": "rotina", "confidence": 0.9}, "risco": {"noul": 0.1},
 "especialista": {"choice": "backend", "confidence": 0.9},
 "skill": {"choice": "nenhuma", "confidence": 0.9, "probabilities": {"nenhuma": 0.9}},
 "entregavel_texto": {"noul": 0.1}, "tarefa": {"choice": "nova", "confidence": 0.9}}}
EOF
echo '{"hook_event_name":"UserPromptSubmit","session_id":"s1","prompt":"cria o endpoint de exportação de pedidos"}' | gancho > "$BASE/saida2.json"
TID="$(json "$EST/sessoes/s1.json" "d['tarefa_corrente']")"
[[ "$TID" =~ ^T-[0-9]{8}-[0-9]{4}$ ]] || falha "sem tarefa corrente ($TID)"
echo "   tarefa: $TID · modelo: $(json "$EST/sessoes/s1.json" "d['ultima']['modelo']") · especialista: $(json "$EST/sessoes/s1.json" "d['ultima']['especialista']")"
grep -q "$TID" "$BASE/saida2.json" || falha "contexto sem o ID da tarefa"

passo "4. segunda mensagem: retomada da mesma tarefa"
python3 -I - "$ROTEADOR_RESPOSTAS" "$TID" <<'EOF'
import json, sys
d = json.load(open(sys.argv[1]))
d["respostas"]["tarefa"] = {"choice": sys.argv[2], "confidence": 0.85}
d["respostas"]["nivel"] = {"choice": "simples", "confidence": 0.9}
json.dump(d, open(sys.argv[1], "w"))
EOF
echo '{"hook_event_name":"UserPromptSubmit","session_id":"s1","prompt":"ok, pode seguir"}' | gancho > /dev/null
[ "$(json "$EST/sessoes/s1.json" "d['tarefa_corrente']")" = "$TID" ] || falha "não retomou $TID"
MOTIVO="$(tail -n 1 "$EST/decisoes.jsonl" | python3 -I -c 'import json,sys; print(json.load(sys.stdin).get("tarefa_motivo"))')"
[ "$MOTIVO" = escolha ] || falha "motivo da tarefa: $MOTIVO"
echo "   retomou $TID · motivo: $MOTIVO · retomar: $(json "$EST/sessoes/s1.json" "d['ultima']['retomar']")"
[ "$(json "$EST/tarefas/indice.json" "len(d['tarefas'])")" = 1 ] || falha "criou tarefa a mais"

passo "5. comandos ($([ -n "$RUST" ] && echo rust || echo python))"
"${CLI[@]}" tarefa listar | sed 's/^/   /'
echo '{"session_id":"s1"}' | "${CLI[@]}" status-linha | sed 's/^/   /'
"${CLI[@]}" tarefa fechar "$TID" | grep '"estado"' | sed 's/^/   /'
[ "$(json "$EST/tarefas/$TID.json" "d['estado']")" = concluida ] || falha "não fechou"

passo "6. só configuração e regras versionáveis no projeto"
git -C "$PROJ" check-ignore -q .claude/roteador/config.json && falha "config.json ignorado"
git -C "$PROJ" check-ignore -q .claude/roteador/regras.md && falha "regras.md ignorado"
for dado in tarefas/indice.json sessoes/s1.json decisoes.jsonl modo status.txt; do
  git -C "$PROJ" check-ignore -q ".claude/roteador/$dado" || falha "$dado não está ignorado"
done
echo "   versionáveis: $(cd "$PROJ" && git add -A -n .claude/roteador | sed 's/^add //' | tr '\n' ' ')"

passo "7. nada fora do diretório temporário"
[ "$(git -C "$REPO" status --porcelain)" = "$ANTES" ] || falha "o repositório mudou"
echo "   repositório intacto; estado só em <tmp>"
echo
echo "SIMULAÇÃO OK"
