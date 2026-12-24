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
