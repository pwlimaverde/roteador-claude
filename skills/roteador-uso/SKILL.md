---
name: roteador-uso
description: "Como a sessão principal usa a decisão do roteador: modelo, especialista, skill, tarefa (T-AAAAMMDD-NNNN), retomada após limite e atalhos. Use quando a mensagem trouxer o bloco [roteador] ou [tarefa], ou quando o usuário perguntar como o roteador funciona."
---

# Uso do roteador

O roteador roda antes de cada mensagem e injeta um bloco curto. Ele não executa nada:
quem executa é a sessão ou, no modo `on`, também o subagente indicado.

No modo `on`, faça você mesmo a pergunta, a conferência ou a mudança que caiba em cerca de 10 chamadas
de ferramenta. Delegue trabalho com muita saída, partes independentes ou implementação com pedido
fechado. Antes de repassar um fato que orienta uma decisão, confira-o na fonte.

## O bloco da decisão

- `nível · modelo · especialista`: no modo `on`, se delegar, use o especialista com o
  `model` indicado. No modo `skills`, só a skill vale.
- `responda você mesmo, nesta sessão`: pergunta simples; não abra subagente para ela.
- `skill`: use a skill indicada antes de começar (se delegar, instrua o subagente a fazê-lo). O bloco diz
  como: pela ferramenta Skill ou lendo o `SKILL.md`. Se ela não couber no pedido, siga sem ela.
- `tarefa: T-AAAAMMDD-NNNN`: a identidade do trabalho. Repasse ao subagente; quem abre uma
  execução ponta a ponta usa `execucao iniciar --tarefa T-…`.
- `retomar: sim`: é continuação. Se delegar e já houver subagente desta tarefa, continue com
  `SendMessage` em vez de abrir outro.

## Retomada após limite de uso

A mensagem que começa com `[continuidade]` não é pedido novo. O bloco `[tarefa]` diz qual
tarefa parou e os `agent_id` dos subagentes dela: retome-os pelo `agent_id`. Numa retomada
em fork, os subagentes são da sessão original: abra um novo com o mesmo especialista e
modelo e passe o contexto.

## Relatórios de tarefa

- Quem executou a tarefa grava um relatório curto ao terminar uma mudança ou pesquisa:
  `roteador relatorio salvar --tarefa T-… --tipo correcao|funcionalidade|pesquisa|operacao
  --situacao concluida|parcial|bloqueada`, com `## Objetivo`, `## O que foi feito` (em pesquisa,
  `## O que foi descoberto`), `## Resultado` e `## Pendências` no stdin. Alvo: 1.500 caracteres,
  sem narrativa nem saída de comando. Datas, branch e commits o comando preenche; `concluida`
  fecha a tarefa. Pergunta simples não gera relatório.
- Para "o que foi corrigido?", "por que mudou?" ou "o que falta?", consulte os relatórios antes
  de reler código e git: `roteador relatorio buscar <palavras>`, `listar [--dias N] [--tipo …]` e
  `mostrar T-…`.

## Atalhos do usuário

- `@T-AAAAMMDD-NNNN` no início força a tarefa.
- `#rapido`, `#padrao`, `#profundo` forçam o nível; `$<skill>` força a skill (o nome
  curto basta: `$pdf`).
- `>>` no início pula o roteador (a tarefa corrente continua).
- `/roteador:roteador on|skills|sombra|off|status` troca o modo; `/roteador:tarefas` lista as tarefas abertas;
  `/roteador:relatorios` lista e busca os relatórios.
- `/roteador:roteador compactar <tokens|auto>` muda o limite de compactação do modelo da sessão principal;
  `/roteador:roteador direto <tokens|on|off>`, até que tamanho ela responde perguntas simples sozinha.

`roteador atualizar --estado` mostra a versão ativa e a última checagem; `--voltar` desfaz a última
atualização. Ambos valem para as próximas sessões.

`roteador catalogo` mostra as skills e os agentes que o roteador achou e o que ficou de fora.
`roteador porque <skill>` explica uma escolha, `roteador gastos` mostra o consumo e
`roteador mapa <arquivo>` lista as declarações de um arquivo grande antes de lê-lo.

`[cota]` no contexto: conclua o passo, grave o relatório `parcial` e pare; a tarefa é retomada sozinha.

As regras do projeto chegam no início da sessão; cada mensagem traz só um lembrete.
