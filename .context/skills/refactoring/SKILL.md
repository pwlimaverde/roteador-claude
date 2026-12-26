---
type: skill
name: Refactoring
description: Refactor code safely with a step-by-step approach. Use when Improving code structure without changing behavior, Reducing code duplication, or Simplifying complex logic
skillSlug: refactoring
phases: [E]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---
## Workflow

1. Garanta cobertura antes: testes da área e casos do corpus; sem rede de proteção, escreva os testes primeiro
2. Identifique o alvo específico: regra dentro de um comando ou gancho → `rust/nucleo`; I/O no núcleo → `rust/cli`; duplicação entre `rust/cli` e `rust/ferramentas` → um lugar só
3. Um tipo de mudança por vez; commits pequenos e frequentes
4. Valide cada passo com `cargo test --workspace` e `cargo clippy --workspace --all-targets -- -D warnings`, em `rust/` (no VPS não compile: use o CI)
5. Verifique que nenhum comportamento mudou — caso do corpus diferente = comportamento alterado

## Examples

**Tirar a regra do comando (alvo clássico do projeto):**
```rust
// Antes: a regra de transição mora no comando, que também lê e grava o arquivo
if estado == "concluida" && novo == "aberta" { return 1; }

// Depois: o comando orquestra; a regra é pura e testável em rust/nucleo
let Some(novo) = Estado::de_nome(novo) else { return 1 };
if !pode_transicionar(Some(estado), novo) { return 1; }
```

## Quality Bar

- Nunca refatorar sem testes; passos pequenos com commit a cada um
- Comportamento idêntico: mesma saída, mesmos arquivos de estado, mesmo código de saída
- `corpus/casos.json` não muda numa refatoração
- Refatoração não mistura com feature/fix no mesmo commit
- Sem `unwrap()` novo; o erro continua via `?` ou com saída segura

## Resource Strategy

- Add `scripts/` only when the task is fragile, repetitive, or benefits from deterministic execution.
- Add `references/` only when details are too large or too variant-specific to keep in `SKILL.md`.
- Add `assets/` only for files that will be consumed in the final output.
- Keep extra docs out of the skill folder; prefer `SKILL.md` plus only the resources that materially help.
