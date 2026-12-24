# Decisões do desenvolvimento

Uma linha por decisão, com o motivo. Complementa a seção 10 do plano 49 onde ele é
omisso ou deixou de valer com a extração para repositório próprio.

| # | Fase | Decisão | Motivo |
|---|---|---|---|
| D01 | 0 | O repositório próprio substitui `smart-agent-config/ferramentas/roteador/` (plano 5.1) | O dono antecipou a extração; o plano 49 trata o monorepo como destino das fases 1-3 |
| D02 | 0 | `avaliar_casos.json` e `corpus/exemplos.jsonl` revisados: sem dado pessoal, caminho, ID de modelo, horário nem máquina; ficam | Frases sintéticas do domínio do projeto e decisões já mascaradas (sessão como rótulo `sNN`) |
| D03 | 0 | "Memória livre" para o portão de build = coluna `available` do `free -m` (≥ 3 GB) | `free` exclui cache que o kernel devolve sob pressão; `available` é a medida que o próprio kernel usa |
| D04 | 0 | Usar o toolchain Rust já instalado em `/root/.cargo` (1.100.1), sem instalar nada novo | O dono autorizou build no servidor; o toolchain já existe e só não está no `PATH` |
