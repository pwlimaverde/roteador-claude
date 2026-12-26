---
type: skill
name: Api Design
description: Design the contracts of the roteador, i.e. CLI commands, hook JSON, config.json and state files. Use when Adding or changing a command, hook event, config key or state format, or Planning contract versioning
skillSlug: api-design
phases: [P, R]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---
## Workflow

O roteador não expõe serviço de rede. Os contratos dele são a linha de comando, o JSON dos
ganchos, a configuração e os arquivos de estado.

1. Identifique qual contrato muda:
   - **Comando** do binário `roteador` (clap, em `rust/cli/src/main.rs`)
   - **Gancho**: JSON do evento na entrada e `hookSpecificOutput` na saída (`hooks/hooks.json` registra os eventos)
   - **Configuração** v2: `.claude/roteador/config.json`, lida em `rust/cli/src/roteador.rs` e normalizada por `rust/nucleo/src/config.rs`; o modelo é `modelos/config.json`
   - **Estado**: `decisoes.jsonl`, `sessoes/`, `tarefas/` e `execucao/` em `.claude/roteador/`
   - **Classificador**: perguntas e respostas da porta `Classificador` (`rust/cli/src/classificador.rs`)
2. Escreva o caso no corpus (`corpus/casos.json`) antes do código: entrada, respostas gravadas e saída esperada
3. Ponha a regra em `rust/nucleo` (função pura) e o I/O em `rust/cli`
4. Defina o que acontece com entrada inválida e com o classificador fora do ar
5. Planeje a compatibilidade: chave nova é opcional e tem padrão; formato novo de configuração passa por `roteador config migrar`
6. Registre a decisão em `docs/decisoes.md` e a mudança no `README.md` e no `CHANGELOG.md`

## Examples

**Política em JSON (o contrato que o corpus confere):**
```bash
jq -n --slurpfile c modelos/config.json '{config: $c[0], texto: "corrige o teste", falha: "timeout"}' \
  | bin/roteador politica
```

**Subcomando novo:**
```rust
/// Mostra as skills e os agentes achados, de onde vieram e o que ficou de fora.
Catalogo {
    #[arg(long)]
    json: bool,
},
```

## Quality Bar

- `corpus/casos.json` é o contrato: saída alterada sem querer é regressão
- `corpus gravar` regrava o esperado; só use com o diff revisado caso a caso
- O gancho nunca derruba a sessão: entrada ruim ou erro interno sai com código 0
- Erro externo vira código curto (`timeout`, `http_<status>`, `chave_ausente`), nunca o corpo da resposta
- Repetir o mesmo evento não duplica tarefa nem execução
- Arquivo gravado por uma versão anterior continua legível

## Resource Strategy

- Add `scripts/` only when the task is fragile, repetitive, or benefits from deterministic execution.
- Add `references/` only when details are too large or too variant-specific to keep in `SKILL.md`.
- Add `assets/` only for files that will be consumed in the final output.
- Keep extra docs out of the skill folder; prefer `SKILL.md` plus only the resources that materially help.
