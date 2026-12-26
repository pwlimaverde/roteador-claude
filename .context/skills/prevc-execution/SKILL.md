---
type: skill
name: PREVC Execution
description: Fase E (Execution) do workflow PREVC - Construir o que foi planejado. Ativar após conclusão da fase R (Review), quando design e arquitetura estão aprovados.
skillSlug: prevc-execution
phases: [E]
skills: [commit-message, refactoring, documentation]
trigger: auto
generated: 2026-05-31
status: filled
scaffoldVersion: "2.0.0"
---

# PREVC - Execution (Fase E)

Workflow para a fase de execução do sistema PREVC.

## Objetivo

Implementar o código seguindo as especificações aprovadas.

## Quando Ativar

- Após conclusão da fase R (Review)
- Design e arquitetura aprovados
- Pronto para implementar

## Skills Associados

- [commit-message](../commit-message/SKILL.md) - Mensagens de commit
- [refactoring](../refactoring/SKILL.md) - Refatoração segura
- [documentation](../documentation/SKILL.md) - Documentação

## Etapas

### 1. Preparar Ambiente

```bash
git switch dev && git pull --ff-only
git switch -c feature/[nome-da-feature]
```

### 2. Implementar Tarefa

Para cada tarefa em `tasks.md`:

```
1. Leia a spec da tarefa
2. Implemente seguindo padrões:
   - clippy e rustfmt limpos, erros com `Result` e `?`
   - regra pura em rust/nucleo, I/O em rust/cli
3. Identificadores seguem o vizinho (o código usa nomes em pt-br)
4. Comentários em Português
5. Consulte docs/libs/ para as bibliotecas usadas
```

### 3. Verificar Qualidade

```bash
cd rust
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
```

No VPS não compile: faça push da branch e confira o CI.

### 4. Commit

Use o skill `commit-message`:

```bash
git add [arquivos]
git commit -m "feat: descrição em pt-br"
```

### 5. Atualizar Progresso

Marque tarefas concluídas em `tasks.md`:

```markdown
- [x] Tarefa 1 - Concluída
- [ ] Tarefa 2 - Em progresso
- [ ] Tarefa 3 - Pendente
```

## Padrões de Código

### Estrutura de Arquivos

```rust
//! O que o módulo faz e a invariante que ele mantém.

use std::path::Path;

/// Gravação atômica, modo 600, recuo `n` e `\n` no fim.
pub fn gravar_json_recuo(caminho: &Path, dado: &Value, recuo: usize) -> io::Result<()> { ... }
```

- Sem `unwrap()`, `expect()`, `panic!` nem `unsafe` em produção (lints do workspace)
- Dependência nova entra em `[workspace.dependencies]` de `rust/Cargo.toml`, com o motivo

## Outputs

- Código implementado
- Commits seguindo Conventional Commits
- `tasks.md` atualizado

## Gate para Próxima Fase

Antes de ir para Validation (V):

- [ ] Todas as tarefas implementadas
- [ ] Código formatado e linted
- [ ] CI da branch verde
- [ ] Commits organizados

## Atualizar Status

```yaml
# .context/workflow/status.yaml
phases:
  E:
    status: completed
```

## Próxima Fase

→ [prevc-validation](../prevc-validation/SKILL.md)
