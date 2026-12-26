---
type: skill
name: Documentation
description: Generate and update technical documentation. Use when Documenting new features or APIs, Updating docs for code changes, or Creating README or getting started guides
skillSlug: documentation
phases: [P, C]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---
## Workflow

1. Identifique o público e o lugar certo:
   - Uso e comandos: `README.md`
   - Mudança por versão: `CHANGELOG.md`
   - Decisão e motivo: `docs/decisoes.md`
   - Plano: `docs/planejamento/`
   - Biblioteca externa: `docs/libs/<lib>.md`
   - Invariante do código: `///` no item ou `//!` no módulo
2. Escreva em **pt-br com acentuação correta**
3. Documente o *porquê* e as invariantes — não repita o que o código já mostra
4. Inclua exemplos que funcionem com o binário atual
5. Atualize a doc na mesma branch da mudança de código

## Examples

**Rust (doc comment em pt-br):**
```rust
/// Trava exclusiva; erro `TimedOut` se não vier em `espera`.
pub fn travar(caminho: &Path, espera: Duration) -> io::Result<Trava> { ... }
```

**Módulo:**
```rust
//! Núcleo puro do roteador: sem arquivo, rede, relógio nem ambiente.
//!
//! A mesma entrada dá sempre a mesma saída, conferida caso a caso pelo corpus de contrato.
```

## Quality Bar

- Comentários em pt-br; identificadores seguem o vizinho (o código usa nomes em pt-br)
- Exemplos copiáveis e coerentes com o código atual
- Regra crítica com exemplo concreto (nível em falha, herança na continuação, retomada)
- Sem duplicação: o `README.md` resume e aponta para `docs/`
- `docs/historico/` é registro: não reescreva
- Sem segredos, caminhos pessoais ou referências a arquivos temporários

## Resource Strategy

- Add `scripts/` only when the task is fragile, repetitive, or benefits from deterministic execution.
- Add `references/` only when details are too large or too variant-specific to keep in `SKILL.md`.
- Add `assets/` only for files that will be consumed in the final output.
- Keep extra docs out of the skill folder; prefer `SKILL.md` plus only the resources that materially help.
