---
name: roteador-uso
description: "Como a sessão coordenadora usa a decisão do roteador: modelo, especialista, skill, tarefa (T-AAAAMMDD-NNNN), retomada após limite e atalhos. Use quando a mensagem trouxer o bloco [roteador] ou [tarefa], ou quando o usuário perguntar como o roteador funciona."
---

# Uso do roteador

O roteador roda antes de cada mensagem e injeta um bloco curto. Ele não executa nada:
quem executa é a sessão (modo `skills`) ou o subagente indicado (modo `on`).

## O bloco da decisão

- `nível · modelo · especialista`: no modo `on`, delegue ao especialista com o `model`
  indicado. No modo `skills`, só a skill vale.
- `responda você mesmo, nesta sessão`: vale sobre o papel de coordenadora, só naquela mensagem.
- `skill`: use a skill indicada antes de começar (ou instrua o subagente a fazê-lo). O bloco diz
  como: pela ferramenta Skill ou lendo o `SKILL.md`. Se ela não couber no pedido, siga sem ela.
- `tarefa: T-AAAAMMDD-NNNN`: a identidade do trabalho. Repasse ao subagente; quem abre uma
  execução ponta a ponta usa `execucao iniciar --tarefa T-…`.
- `retomar: sim`: é continuação. Se já houver subagente desta tarefa, continue com
  `SendMessage` em vez de abrir outro.

## Retomada após limite de uso

A mensagem que começa com `[continuidade]` não é pedido novo. O bloco `[tarefa]` diz qual
tarefa parou e os `agent_id` dos subagentes dela: retome-os pelo `agent_id`. Numa retomada
em fork, os subagentes são da sessão original: abra um novo com o mesmo especialista e
modelo e passe o contexto.

## Atalhos do usuário

- `@T-AAAAMMDD-NNNN` no início força a tarefa.
- `#rapido`, `#padrao`, `#profundo` forçam o nível; `$<skill>` força a skill (o nome
  curto basta: `$pdf`).
- `>>` no início pula o roteador (a tarefa corrente continua).
- `/roteador on|skills|off|status` troca o modo; `/tarefas` lista as tarefas abertas.
- `/roteador compactar <tokens|auto>` muda o limite de compactação da sessão coordenadora;
  `/roteador direto <tokens|on|off>`, até que tamanho ela responde perguntas simples sozinha.

`roteador catalogo` mostra as skills e os agentes que o roteador achou e o que ficou de fora.

As regras do projeto chegam no início da sessão; cada mensagem traz só um lembrete.
