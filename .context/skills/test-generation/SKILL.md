---
type: skill
name: Test Generation
description: Generate comprehensive test cases for code. Use when Writing tests for new functionality, Adding tests for bug fixes (regression tests), or Improving test coverage for existing code
skillSlug: test-generation
phases: [E, V]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---
## Workflow

1. Siga a skill `test-rust` (padrão canônico) e escolha o tipo: unitário, integração ou caso do corpus
2. Liste os comportamentos a testar: caminho feliz, bordas, variantes de erro
3. Cubra as invariantes do projeto quando tocadas: evento repetido, falha do classificador, gravação concorrente, JSON ilegível, segredo mascarado
4. Use arquivos reais em pasta temporária e o classificador gravado; nunca a rede
5. Nomes comportamentais em pt-br; um Act por teste
6. Garanta determinismo e isolamento (sem dependência de ordem; prazo em processo externo)

## Examples

**Unitário (regra pura, em `rust/nucleo`):**
```rust
#[test]
fn risco_sobe_um_nivel() {
    let r = json!({"nivel": {"choice": "rotina", "confidence": 0.9}, "risco": {"noul": 0.9}});
    let d = decidir(&config(), &r, &Entrada::default());
    assert_eq!(d["nivel_final"], "dificil");
    assert_eq!(d["escalada"], "risco");
}
```

**Integração (binário real, em `rust/cli/tests/`):**
```rust
#[test]
fn passo_invalido_nao_grava() {
    let temp = Temporario::novo("roteador-exemplo-").unwrap();
    let saida = Command::new(env!("CARGO_BIN_EXE_roteador"))
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", temp.0.join("home"))
        .args(["execucao", "--projeto"])
        .arg(&temp.0)
        .args(["passo", "x", "inexistente"])
        .output()
        .unwrap();
    assert!(!saida.status.success());
    let erro = String::from_utf8_lossy(&saida.stderr);
    assert!(erro.contains("invalid choice"), "{erro}");
    assert!(!temp.0.join(".claude/roteador/execucao/x.json").exists());
}
```

## Quality Bar

- Testar comportamento, não implementação; validar o motivo do erro, não só que falhou
- Mudança de decisão ou de saída de gancho entra em `corpus/casos.json`
- Todo bugfix entra com teste de regressão na mesma branch
- Testes que dependem de `sh` ou systemd ficam sob `#[cfg(unix)]`; os demais rodam também no Windows
- Nenhum teste usa a chave real nem o estado da máquina

## Resource Strategy

- Add `scripts/` only when the task is fragile, repetitive, or benefits from deterministic execution.
- Add `references/` only when details are too large or too variant-specific to keep in `SKILL.md`.
- Add `assets/` only for files that will be consumed in the final output.
- Keep extra docs out of the skill folder; prefer `SKILL.md` plus only the resources that materially help.
