---
type: agent
name: Database Specialist
description: Design and maintain the file-based state (JSON, JSONL, locks, atomic writes)
agentType: database-specialist
phases: [P, E]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---

## Responsibilities

- O roteador não usa banco: o estado são arquivos JSON e JSONL. Manter formato, concorrência e limpeza deles.
- Manter a gravação atômica, as travas e o giro de log (`rust/cli/src/armazem.rs`).
- Garantir que leitura seguida de escrita acontece sob a mesma trava.
- Definir o que ocorre com arquivo ilegível, sem apagar dados em silêncio.
- Manter legíveis os arquivos gravados por versões anteriores.

## Key Files

- `<projeto>/.claude/roteador/`: `decisoes.jsonl`, `compactacoes.jsonl`, `sessoes/`, `tarefas/`, `execucao/`
- `~/.claude/roteador-continuidade/`: estado das sessões e `log.jsonl`
- `rust/cli/src/`: `tarefas.rs`, `execucao.rs`, `continuidade.rs`, `roteador.rs` (sessões e decisões) e `compactador.rs`
- `rust/nucleo/src/formato.rs`: formato do JSON

## Quality Checks

- Teste com gravações simultâneas para todo arquivo alterado por mais de um processo.
- Teste com JSON corrompido e com arquivo de versão anterior.
- Arquivos privados (modo 600 no Unix) e texto do usuário mascarado.
- Espera por trava cabe no prazo do gancho.
- Só `config.json` e `regras.md` vão para o git.
