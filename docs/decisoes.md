# Decisões do desenvolvimento

Uma linha por decisão, com o motivo. Complementa a seção 10 do plano 49 onde ele é
omisso ou deixou de valer com a extração para repositório próprio.

| # | Fase | Decisão | Motivo |
|---|---|---|---|
| D01 | 0 | O repositório próprio substitui `smart-agent-config/ferramentas/roteador/` (plano 5.1) | O dono antecipou a extração; o plano 49 trata o monorepo como destino das fases 1-3 |
| D02 | 0 | `avaliar_casos.json` e `corpus/exemplos.jsonl` revisados: sem dado pessoal, caminho, ID de modelo, horário nem máquina; ficam | Frases sintéticas do domínio do projeto e decisões já mascaradas (sessão como rótulo `sNN`) |
| D03 | 0 | "Memória livre" para o portão de build = coluna `available` do `free -m` (≥ 3 GB) | `free` exclui cache que o kernel devolve sob pressão; `available` é a medida que o próprio kernel usa |
| D04 | 0 | Usar o toolchain Rust já instalado em `/root/.cargo` (1.100.1), sem instalar nada novo | O dono autorizou build no servidor; o toolchain já existe e só não está no `PATH` |
| D05 | 1 | Além das quatro variáveis do pedido, `ROTEADOR_CONFIG`, `ROTEADOR_RAIZ_REPOSITORIO` e `ROTEADOR_COMANDOS` (módulo `hooks/caminhos.py`) | Config, raiz do repositório e destino dos stubs também eram derivados do layout do monorepo |
| D06 | 1 | O despacho do subagente é gravado no `PreToolUse` e no `PostToolUse` (Agent/Task), não só no `PostToolUse` | Subagente síncrono interrompido pelo limite nunca dispara o `PostToolUse`; o `Pre` cobre esse caso |
| D07 | 1 | `limite.despacho` só recebe o despacho feito depois do último pedido do dono (`pedido_em`) | Sem isso um limite numa tarefa nova reabriria o subagente de uma tarefa antiga |
| D08 | 1 | O marcador `stub-skill` vale como comentário HTML no início, aceitando outros comentários antes | O stub gerado começa pela marca de arquivo gerado; o plano pedia só `^\s*<!--stub-skill-->` |
| D09 | 1 | Retorno interno não injeta relatórios nem avisos (só atualiza a atividade) | Fluxo-alvo do plano 4.5; o relatório sai no despertar ou na mensagem seguinte do dono |
| D10 | 1 | A forma com guarda do N1 (1.3) fica documentada (`docs/ganchos-registrados.md`) e vai para o script de troca, sem mexer no settings global | Regra desta etapa: settings global e ganchos ativos não mudam sem aprovação do dono |
| D11 | 2 | Trabalhador destacado por padrão, mas sob unit systemd com `KillMode` diferente de `process`/`none` as retomadas rodam no próprio verificador, em threads (máx. 2) | Com o `KillMode=control-group` padrão, o systemd mata o filho destacado quando o serviço oneshot termina; a unit gerada pelo instalador traz `KillMode=process` |
| D12 | 2 | O `retomada_pid` é gravado ao lançar e apagado ao terminar; `retomando` com PID morto há mais de 1 min volta para a fila | Recuperação rápida de trabalhador morto sem depender do timeout de 4 h; sem PID velho ocupando vaga |
| D13 | 2 | As partes fixas da delegação e da entrega contínua também vão para o `SessionStart` (`REGRA_DELEGACAO`, `REGRA_ENTREGA_INICIO`); a mensagem leva só o que muda | Só tirar a regra do dono não basta para o teto de 1.200 caracteres do aceite 2.3 |
| D14 | 2 | `REGRA_COORDENADOR` reescrita mais curta, com o mesmo conteúdo e as frases que os testes exigem | Mesmo motivo (teto de 1.200); o plano manda mantê-la por mensagem |
| D15 | 2 | O estado da sessão guarda em que modo as regras foram injetadas; sem marca (gancho de `SessionStart` ausente) ou com troca de modo, a mensagem injeta o bloco uma vez | O bloco do `on` tem a delegação e o do `skills` não; sessão aberta antes da troca não pode ficar sem regra |
| D16 | 2 | O log só deixa de ser lido para a decisão anterior depois que a sessão tem uma decisão gravada no arquivo novo | O `SessionStart` cria o arquivo só com as regras; sessões antigas ainda têm a decisão no log (transição) |
| D17 | 2 | `politica.versao: 2` e `regras.no_inicio: true` ligados na configuração do repositório; reversão = editar o JSON | É o comportamento-alvo do plano; as chaves permitem voltar sem código |
| D18 | 2 | Recalibração offline com o corpus registrado (`corpus/exemplos.jsonl`, 30 decisões reais mascaradas), reconstruindo as respostas do Jev e usando como anterior a decisão anterior da mesma sessão | O plano pede 30 casos reais mascarados; o corpus já é isso e não exige Jev nem dado novo da máquina |
| D19 | 2 | O orçamento de relatórios do `SessionStart` encolhe pelo tamanho das regras (mínimo 2.000) | Regras + relatórios + avisos podiam passar do teto de 10.000 caracteres do `additionalContext` |
| D20 | 2 | `status-linha` imprime a linha da sessão e, embaixo, a da continuidade | Substitui os dois `cat` do `statusLine` atual por um comando só |
- Fase 3: a pergunta `tarefa` substitui a `continuacao` no modo padrão (`tarefas.modo: "escolha"`); o modo antigo fica em `"continuacao"` para reverter sem código. Motivo: o plano 4.3 troca o sim/não pela escolha entre tarefas abertas.
- Fase 3: a escolha de tarefa entra na política como continuação com a confiança da escolha (não 1,0). Motivo: manter o rebaixamento por continuação proporcional à certeza.
- Fase 3: o ID usa a data UTC e a poda dos contadores guarda 2 dias. Motivo: evitar ID repetido na virada do dia sob espera da trava.
- Fase 3: `StopFailure` não reabre tarefa final (`concluida`/`abandonada`). Motivo: limite não é pedido do dono.
- Fase 3: falha do classificador mantém a tarefa corrente em vez de criar uma nova. Motivo: não poluir o índice com uma tarefa por timeout.
