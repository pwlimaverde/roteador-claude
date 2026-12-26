---
name: test-rust
description: Padrão de testes em Rust do roteador, com unitários inline, integração em tests/ com o binário real, corpus de contrato, isolamento por pasta temporária, ambiente limpo, classificador gravado e diferenças entre Linux e Windows. Use ao escrever ou revisar testes de qualquer crate do workspace.
---
# Diretrizes de Testes em Rust

Padrão de testes do workspace em `rust/` (`nucleo`, `cli` e `ferramentas`).

> Princípio-mestre: **um teste bom é determinístico, independente, rápido e legível.**
> Se você precisa rodar duas vezes para "ver se passa", o teste está errado, não o código.

---

## 1. Taxonomia dos Testes

| Tipo | Onde mora | Quando usar |
| --- | --- | --- |
| **Unitário** | inline no `src/`, sob `#[cfg(test)]` | Regra pura, conversão, validação, função privada |
| **Integração** | `rust/cli/tests/` e `rust/ferramentas/tests/` | Comportamento do binário: argumentos, saída, código e arquivos gravados |
| **Corpus de contrato** | `corpus/casos.json` | Decisão da política e saída dos ganchos, com a resposta do classificador gravada |

O corpus é conferido por `rust/cli/tests/corpus.rs` e por `roteador-ferramentas corpus conferir`.
Calibrar o classificador real é outra coisa: `roteador avaliar`, que usa a chave e a rede, e não
faz parte da suíte.

---

## 2. Estrutura e Organização Física

### 2.1. Unitários

- No próprio arquivo, num submódulo com `use super::*;`, para acessar itens privados.
- `rust/nucleo` é puro: o teste passa os dados e confere o retorno, sem arquivo nem mock.

```rust
#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn gatilho_curto_e_palavra_inteira() {
        let g = vec!["pr".to_string()];
        assert!(tem_gatilho("revisa o pr 42", &g));
        assert!(!tem_gatilho("revisa o problema de prod", &g));
    }
}
```

### 2.2. Integração

- Um arquivo por assunto em `tests/` (`catalogo.rs`, `execucao.rs`, `segredos.rs`…). O Cargo
  compila cada um como um binário de teste separado.
- O teste chama o binário real por `env!("CARGO_BIN_EXE_roteador")`.
- Helpers ficam no próprio arquivo, numa struct que monta o projeto (`Projeto`, `Casa` ou `Ambiente`). O que serve a vários arquivos fica em
  `roteador-ferramentas` (`corpus::Temporario`), que é `dev-dependency` da `cli`.

### 2.3. Nomenclatura

- Nome em **pt-br** e sobre o comportamento:
  - Vago: `fn testa_validar()`
  - Bom: `fn payload_acima_do_teto_e_reprovado_e_descricao_longa_vira_aviso()`
- Comentários em pt-br, só onde o motivo não é óbvio.

---

## 3. Anatomia de um Teste — Padrão AAA

**Arrange** prepara o projeto, **Act** executa uma ação, **Assert** confere o resultado. Um fluxo
curto em sequência (iniciar, passo, pendentes) pode ficar num teste só quando o objeto é o fluxo.

```rust
#[test]
fn passos_avancam() {
    let p = Projeto::novo();
    p.execucao(&["iniciar", "t1", "--branch", "feature/x"]);

    let (codigo, saida) = p.execucao(&["passo", "t1", "push", "--sha", "abc"]);

    assert_eq!(codigo, 0, "{saida}");
    assert_eq!(p.estado("t1")["proximo_passo"], json!("ci_branch"));
}
```

---

## 4. Asserções e Resultados

- `assert_eq!` / `assert_ne!` em vez de `assert!(a == b)`: imprimem os dois valores ao falhar.
- Em teste do binário, passe a saída como mensagem: `assert_eq!(codigo, 0, "{saida}")`.
- Caminho de erro: confira o código de saída **e** o motivo (`saida.contains("configuração inválida")`).
- Confira também o que **não** aconteceu: arquivo não criado, segredo ausente da saída.
- Os lints do workspace negam `unwrap`, `expect` e `panic!`. Em teste eles são liberados de forma
  explícita, nunca no código de produção:
  - arquivo em `tests/`: `#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]`
  - módulo inline: `#[allow(clippy::unwrap_used)]` sobre o `mod`

---

## 5. Isolamento

- O Cargo roda os testes **em paralelo**. Nenhum depende de ordem nem do resultado de outro.
- **Pasta própria**: `Temporario::novo("roteador-<assunto>-")`, apagada ao sair do escopo.
- **Ambiente limpo** no processo filho: `env_clear()` e só o necessário (`PATH`, `HOME` apontando
  para a pasta temporária, `CLAUDE_PROJECT_DIR`). Sem isso o teste lê a chave, a configuração e o
  estado reais da máquina.
- Não altere variáveis de ambiente do processo de teste: elas são globais e causam corrida.
- Sem `sleep` para esperar estado; processo externo sempre com prazo.

---

## 6. Classificador, git e GitHub

- **Nunca chame o classificador real.** Use as respostas gravadas:
  `ROTEADOR_CLASSIFICADOR=gravado` e `ROTEADOR_RESPOSTAS=<arquivo>`. A chave `falha` do arquivo
  simula erro (`timeout`, `http_500`, `chave_ausente`).
- **git**: repositório real criado na pasta temporária.
- **`gh` e `claude`**: executável falso no `PATH` do teste, como em `rust/cli/tests/execucao.rs`.
- Arquivo de estado é sempre real; mock de arquivo testa o mock.

---

## 7. Corpus de contrato

1. Escreva o caso em `corpus/casos.json`: `nome`, `tipo` e `respostas`, mais:
   - `politica`: `texto` (e, se preciso, `anterior`, `nivel_forcado`, `skill_forcada` ou `falha`)
   - `gancho`: `evento` e `estado_antes` (e `falha_classificador` para simular erro)
2. Rode `corpus gravar` para preencher o `esperado`.
3. **Leia o diff inteiro.** Caso que você não pretendia mudar é regressão, não atualização.

Os casos são sintéticos: sem dado pessoal, caminho de máquina nem segredo. `corpus/catalogo/` é a
biblioteca sintética desses testes; não a troque pela real.

---

## 8. Linux e Windows

- A suíte roda nos dois. Teste que precisa de `sh`, permissões ou systemd fica sob `#[cfg(unix)]`.
- Monte caminhos com `Path::join`, não com `/` em texto.
- O relógio do Windows é grosso: hora não serve como identificador único.
- Trocar um arquivo aberto por outro processo falha no Windows; use `gravar_atomico`, que tenta de novo.

---

## 9. O que cobrir

- Política: nível, escalada por risco, herança na continuação, falha do classificador
- Ganchos: evento repetido, entrada ilegível, kill switch (saída vazia)
- Estado: gravação concorrente, JSON corrompido, arquivo de versão anterior
- Sigilo: chave e segredos fora de saída, log e estado
- Configuração: chave ausente, valor inválido, v1 migrada

---

## 10. Diretrizes de Qualidade

- **Determinismo**: o núcleo recebe a hora como argumento; não leia o relógio no teste para comparar.
- **Fail-closed**: teste a falha e a negação, não só o caminho feliz.
- **Sem testes "flaky"**: teste intermitente é bug; conserte a causa, não o re-execute até passar.
- **Nunca** desligue um teste para o CI passar.
- **Dependência nova** (`rstest`, `proptest`, `insta`…) só com motivo registrado em
  `docs/decisoes.md`; hoje o projeto usa apenas o `#[test]` nativo.

---

## 11. Ferramentas e Execução

| Onde | Como |
|---|---|
| PC de desenvolvimento | os comandos abaixo |
| VPS de produção | **não rode a suíte nem build de release**: faça push e use o CI. Só o teste filtrado de um crate, como em `.claude/regras-agentes-rust.md` |
| CI (`.github/workflows/ci.yml`) | jobs `rust`, `windows`, `release`, `plugin` e `binarios` |

```bash
cd rust
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p roteador --test execucao           # um arquivo de integração
cargo test -p roteador-nucleo gatilho            # filtro por nome

# Corpus com o binário de release
cargo build --release
cargo run --release -p roteador-ferramentas -- corpus conferir --motor "$PWD/target/release/roteador"
```

---

## Referências

- [The Rust Book — Test Organization](https://doc.rust-lang.org/book/ch11-03-test-organization.html)
- [The Rust Book — How to Write Tests](https://doc.rust-lang.org/book/ch11-01-writing-tests.html)
- [The Cargo Book — cargo test](https://doc.rust-lang.org/cargo/commands/cargo-test.html)
