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
| D21 | 3 | a pergunta `tarefa` substitui a `continuacao` no modo padrão (`tarefas.modo: "escolha"`); o modo antigo fica em `"continuacao"` para reverter sem código | o plano 4.3 troca o sim/não pela escolha entre tarefas abertas |
| D22 | 3 | a escolha de tarefa entra na política como continuação com a confiança da escolha (não 1,0) | manter o rebaixamento por continuação proporcional à certeza |
| D23 | 3 | o ID usa a data UTC e a poda dos contadores guarda 2 dias | evitar ID repetido na virada do dia sob espera da trava |
| D24 | 3 | `StopFailure` não reabre tarefa final (`concluida`/`abandonada`) | limite não é pedido do dono |
| D25 | 3 | falha do classificador mantém a tarefa corrente em vez de criar uma nova | não poluir o índice com uma tarefa por timeout |
| D26 | 4 | Pacote chama `roteador_motor` (não `roteador`) | `hooks/roteador.py` tem o mesmo nome; dois módulos `roteador` no `sys.path` se sombreariam |
| D27 | 4 | Migração v1→v2 no próprio arquivo só no layout do plugin (`.claude/roteador/config.json`), com `.v1.bak`; o `roteador.config.json` antigo é lido e normalizado em memória | Os ganchos antigos do monorepo ainda leem a v1; reescrever o arquivo deles quebraria a transição |
| D28 | 4 | O estado da continuidade fica em `~/.claude/roteador-continuidade/` também no plugin, não em `${CLAUDE_PLUGIN_DATA}` | O timer roda fora do Claude Code e precisa achar o estado sem essa variável; o caminho já sobrevive à atualização |
| D29 | 4 | Ganchos do plugin em forma de shell com `py -3` primeiro e `python3` depois, preservando o código de saída (`if … then exec …`) | No Windows o `python3` pode ser o atalho da Store; `||` rodaria de novo após um código 2 legítimo do `FileChanged` |
| D30 | 4 | O corpo do roteador e da continuidade continua em `hooks/` (camada de aplicação) usando o núcleo e os adaptadores, em vez de ir inteiro para o pacote | O Python será aposentado no M5.6; mover 3.600 linhas para depois apagá-las não paga o risco; o núcleo puro (o que o Rust porta) está extraído |
| D31 | 4 | Classificador `gravado` (respostas de arquivo) ativado só por `ROTEADOR_CLASSIFICADOR=gravado` | Corpus e paridade Python × Rust sem rede e sem chave, sem risco de a configuração ligá-lo por engano |
| D32 | 4 | Projeto sem `instalar` usa `modelos/config.json` do plugin | Sem configuração o roteador ficaria mudo com status de erro |
| D33 | 4 | Licença fica como pendência do dono (o validador do diretório oficial pede; `--strict` passa sem ela) | Escolha de licença é decisão do dono |
| D34 | 5 | O binário Rust faz sozinho `politica`, `tarefa`, `modo`, `status-linha`, `mascarar` e `versao`; `hook`, `execucao`, `verificar`, `instalar` e `config` são delegados ao `python/entrada.py` com os mesmos argumentos e stdin | O gancho completo é o porte de ~3.400 linhas (roteador + continuidade); fechar o que é verificável por paridade e manter o resto funcionando pelo mesmo binário evita código Rust sem contrato. O porte do `hook` fica como pendência do M5.2 |
| D35 | 5 | `ureq` não entra como dependência nesta etapa (API conferida e registrada em `docs/libs/ureq.md`) | Só o `hook` chama o classificador; dependência sem uso aumentaria build e binário |
| D36 | 5 | Interpretador da delegação em `ROTEADOR_PYTHON_BIN`; `ROTEADOR_PYTHON` continua sendo a pasta do pacote | `ROTEADOR_PYTHON` já é a pasta (contrato de `hooks/caminhos.py`), herdada pelos ganchos e pelo agendador; reusá-la para o interpretador quebrava a delegação (achado da revisão) |
| D37 | 5 | `serde_json` com `preserve_order` e o núcleo sobre `Value` (não structs) | A ordem das chaves decide empates como o `dict` do Python, e a semântica de `dict.get`/verdade do Python fica reproduzível |
| D38 | 5 | Trava pelo `std::fs::File::try_lock` (Rust ≥ 1.89), sem crate | No Linux é `flock`, a mesma do Python (testado: o Rust espera a trava do Python e desiste em 3 s); no Windows o `LockFileEx` cobre o byte travado pelo `msvcrt.locking` |
| D39 | 5 | Casos de `falha` e dos comandos da CLI num script próprio (`ferramentas/paridade_cli.py`), não no corpus | O corpus já está no teto de 100 casos do aceite (60 a 100) |
| D40 | 5 | Comando `mascarar` acrescentado ao Python e versão 0.5.0 em motor Python, motor Rust e plugin | Mesma superfície de comandos nos dois motores; versão única por fase |
| D41 | 5 | Aceite "`roteador hook` sem Jev p50 < 10 ms" fica pendente com o `hook` delegado; medido o que é Rust (`politica` p50 2,3 ms, `status-linha` 1,9 ms, contra 41,6 e 63,1 ms no Python) | O tempo do `hook` hoje é o do Python; só o porte do gancho cumpre esse aceite |
| D-RC1 | RC | Remote Control do roteador numa unit própria (`claude-rc-roteador.service`), `Restart=on-failure`, `MemoryMax=2G`, `OOMScoreAdjust=600`, `--capacity 3`, `bypassPermissions` como a unit do monorepo; o diálogo de confiança da pasta fica para o dono aceitar | Não mexe no `claude-rc.service`; ferramenta de dev cai antes da observabilidade e da prod; aceitar confiança é autorização interativa do dono |
