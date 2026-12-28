# Changelog

Formato: [Keep a Changelog](https://keepachangelog.com/pt-BR/1.1.0/). Versões seguem o
plano 49 (uma por fase entregue).

## [0.11.0] — 2026-12-28

### Acrescentado
- `roteador subagentes encerrar <id>...`: tira da lista o subagente cujo trabalho outra sessão já concluiu.
  Ele deixa de aparecer como "PODE RETOMAR" e de reservar worktree; se voltar a escrever, conta de novo.
- `retencao.tarefa_terminada_horas` (12): a tarefa sem relatório vira `concluida` quando os subagentes
  dela pararam, não há execução pendente e nada mudou nesse prazo. Antes, só fechava após 14 dias.

### Alterado
- Modo `on`: a sessão principal deixa de ser só coordenadora. Ela responde, confere e faz o que cabe em
  cerca de 10 chamadas de ferramenta, e delega o trabalho grande ou isolável no modelo indicado. O
  pedido ao subagente passa a exigir a evidência de cada fato.
- Resposta direta: vale em modelo igual ou superior ao do nível (Haiku, Sonnet, Opus), e um subagente
  anterior na tarefa não a impede mais. Se ele consta como em andamento, o texto traz o `agent_id` e
  manda usar SendMessage em vez de abrir outro. Se a retomada automática assumiu o trabalho dele, ou
  se o limite ainda não reabriu, o texto manda esperar, na resposta direta e na delegação.
- Padrões de `economia`: `modelo_coordenador` `claude-opus-5-6`, `compactar_em` 200000 e
  `direto_ate_tokens` 200000. Um `config.json` já existente não é alterado; veja como atualizar no README.
- Retomada após limite: o pedido de SendMessage só vale se havia subagente, porque a sessão principal
  pode ter feito o trabalho ela mesma.
- `/roteador:roteador on` indica o modelo da configuração, em vez de sempre o Haiku.

### Corrigido
- Máscara de senha em `mysql -p`, `curl -u`, `sshpass -p` e `redis-cli -a`: além da leitura da linha, o
  texto é lido pela gramática do shell (aspas, escapes, `sh -c '...'` e heredoc). Saem inteiras as senhas em
  trechos colados (`'a'\'' b'`), em aspas aninhadas e em comando depois de `\n` num JSON em texto. O que
  as regras já escondiam continua escondido.
- `/roteador:roteador on` não grava mais o limite de compactação por cima de um limite geral
  (`autoCompactWindow` no topo do `settings.json`) ou de outra forma do nome do modelo (`[1m]`, data,
  apelido). `/roteador:roteador compactar <n>` continua gravando.
- Máscara: `mysql -port 3306`, "token de atualização: 256 bits" e o `; ssh -p22` depois de um `mysql -pX`
  não são mais apagados; um JSON com `export MYSQL_PWD=x` continua válido; e `sshpass -p com mosh x` sai
  mascarado.
- Máscara: em `MYSQL_PWD=a\ b` e `MYSQL_PWD=a'b c'`, o que vinha depois do espaço ficava à vista.
- A trava do `SendMessage` vale também para o nome do agente, e não só para o id.
- Reserva de worktree: caminho relativo no pedido também conta, e, sem caminho nenhum, vale a pasta atual.
- Subagente parado aparece uma vez só na mesma mensagem, mesmo quando um fork falho é lido depois.
- Com um subagente parado e outro livre, o aviso cita também o livre. Depois de um fork com relatório, todos
  os avisos mandam conferir o relatório antes de retomar.
- `/roteador:roteador on` avisa quando um limite geral impede o `compactar_em` do `config.json`.
- Máscara: num JSON sem espaços, o segundo segredo (`["senha=a","senha=b"]`) ficava à vista. O `-p` de
  outro programa depois do `mysql` só é poupado quando o valor é porta ou não existe (`docker login -pX`
  sai mascarado; no `ssh`, só antes do host), e número com unidade só é poupado depois de "token".
- Subagente que voltou a escrever depois do limite conta pela última escrita, e não pela hora do erro:
  a reserva do worktree cai na hora certa, e quem travou depois de retomado volta à lista.
- `subagentes encerrar` recusa o subagente cujo trabalho está numa retomada em fork ainda no ar, e o
  fechamento automático da tarefa confere a transcrição dos subagentes, não só o registro.

## [0.10.0] — 2026-12-27

Inclui tudo o que está em 0.9.0, abaixo, que não teve release própria.

### Acrescentado
- `roteador mapa <arquivo>`: declarações de um arquivo Rust, Python, Dart, TypeScript ou JavaScript, com
  as linhas, para ler só o trecho que importa.
- `roteador gastos`: consumo por modelo, tarefa e agente, a partir das transcrições (`--json`).
- `roteador porque <skill>`: por que ela foi ou não indicada na última mensagem.
- `roteador catalogo enxugar`: propõe `skillOverrides` para as skills sem uso. Só propõe.
- Modo `sombra`: decide e registra, sem mostrar nada à sessão nem trocar a conversa na compactação.
  `roteador avaliar --sombra` compara com o que ela usou.
- Reserva por palavras: sem resposta do classificador, a skill é escolhida pelas palavras da
  mensagem, só com folga clara (`classificador.reserva`).
- Pausa pela cota: a 90% da janela de 5 horas ou de 7 dias, a sessão é avisada para salvar o ponto e
  parar; o verificador a retoma após a reabertura (`pausa_cota_pct`). Depende da linha de status.
- Retomada em conversa limpa: pausa longa em conversa grande recomeça pelo ponto salvo, sem reler o
  histórico (`retomada_limpa`). O ponto precisa ser posterior à última mensagem do usuário
  e de no máximo 10 minutos antes do limite.
- Sugestão de sessão nova quando o assunto muda em conversa grande, uma vez por sessão
  (`economia.sessao_nova_acima_de`).
- No modo `on`: limites para subagentes e saída de comandos, conferência do pedido, modelo fixado e
  contagem de chamadas no despacho.
- `roteador subagentes [--sessao <id>]`: mostra tarefa, situação, último passo e próximo passo de cada
  subagente das sessões abertas, inclusive os de uma retomada em fork.
- Andamento periódico: enquanto houver subagente trabalhando, a sessão principal recebe um resumo a
  cada `andamento_min` (30 min por padrão; `0` desliga). O timer confere a cada 15 min.
- Um agente por worktree: `Agent` e `SendMessage` são recusados quando outro agente já trabalha no
  worktree. Basta o pedido citar o caminho; se ele não altera nada ali, a linha
  `somente leitura: <caminho>` libera. A retomada em fork também espera.

### Corrigido
- Subagente parado por limite, ou que some sem entregar, volta à sessão principal com o estado
  parcial. Quando o limite reabre, ela recebe o recado para continuá-lo com SendMessage.
- Com a sessão original aberta, a retomada a acorda para continuar com os próprios subagentes. O fork
  só sai se ela não responder em 10 min, e o início dele é avisado na hora.
- O turno do aviso de início não encerra mais a retomada em fork: quem a conclui é o trabalhador dela.
- Sessão que morre ao continuar o pedido volta a ser retomada: a fala dela sobre um recado do roteador
  não conta mais como "alguém já continuou".
- Com a retomada em fork no ar, a sessão original não recebe ordem de retomar o mesmo subagente, e o
  `SendMessage` para ele é recusado.
- Retomada em fork que falha, ou morre, sem deixar relatório: a sessão original recebe o aviso com os
  subagentes a retomar, mesmo que já tenha lido o de início. O de início vencido não sai mais.
- Recados respeitam `max_despertares_hora`, junto com os relatórios, e são conferidos na entrega.
- O relatório da retomada não fica mais parado enquanto a sessão tem subagente em segundo plano.
- Continuação parada num pedido de permissão não gera mais um fork.
- `estado.json` da continuidade ilegível é copiado para `estado.ilegivel-<hora>-<pid>.json` antes de ser
  regravado, com registro no log.
- A máscara cobre `senha admin: X`, `sshpass -p X`, `redis-cli -a X`, tokens `npm_` curtos e JWT de corpo
  vazio, e mantém frases como "a senha do admin: precisa ser trocada" e "use sshpass -p para passar a senha".

### Limites conhecidos da máscara
- Senha sem aspas dentro de um texto JSON cru (`{"cmd":"password=X"}`) é coberta, mas a troca pode levar
  junto a aspa e a vírgula seguintes. Os JSON do próprio roteador são mascarados campo a campo.
- `a senha é \"X\"`, com aspas escapadas em JSON cru, continua à vista, como na 0.8.1.
- Senha em JSON dentro de `cat <<"EOF"` pode continuar à vista, e `mysql -port 3306` é lido como `-p` com senha.

## [0.9.0] — sem release própria, publicada na 0.10.0

### Acrescentado
- `roteador atualizar`: atualização automática, uma vez por dia. Procura a release nova, confere a
  assinatura Ed25519 e o SHA-256, testa o pacote e o ativa para as próximas sessões. Traz `--voltar`,
  `--estado`, `--adotar` e a variável `ROTEADOR_ATUALIZACAO` (`automatica`, `avisar`, `desligada`).
- A release publica `SHA256SUMS.sig`.

### Alterado
- O aviso de versões diferentes diz se quem ficou para trás foi o motor ou o plugin, e como corrigir.
- `instalar --agendador` grava o lançador de caminho fixo, quando o canal de atualização existe.

### Corrigido
- A máscara de segredos cobre `senha do admin: X`, `curl -u usuario:X` (e o proxy, inclusive
  repetidos ou com a opção entre aspas), `mysql -pX` (também `"-pX"`), `MYSQL_PWD=X` e demais nomes
  terminados em `_pwd`, chaves terminadas em `_id` (`api_secret_id`), tokens `npm_…` e JWT de partes
  curtas. Um JSON com `curl` ou `mysql` em texto continua válido depois de mascarado, e "senha do
  login: o botão" fica intacto.
- A atualização não executa o `claude_bin` da configuração do projeto: usa o `claude` do PATH ou de
  `~/.local/bin`, ou o `ROTEADOR_CONTINUIDADE_CLAUDE` do `.env` do usuário.
- `estado.json` do canal ilegível é copiado e avisado, e a versão que saiu com `--voltar` continua
  bloqueada.
- Trava de arquivo é solta na hora, mesmo que um processo filho recém-criado ainda tenha o descritor.
- Teste de versão nova que estoura o prazo não bloqueia a versão: é repetido depois.
- A retomada automática mantém o nível pedido na mensagem (`#rapido`) acima de `modelo_minimo`.

## [0.8.1] — 2026-12-26

### Acrescentado
- `modelo_minimo`: piso de modelo por especialista. Uma revisão em tarefa de nível baixo não cai mais
  em um modelo menor que o declarado para o revisor. Vale também na retomada, sem mudar o nível da
  tarefa, e a linha de status mostra o modelo usado. `roteador validar` confere os nomes.

### Corrigido
- README e skill `roteador-uso`: os comandos do plugin levam o prefixo dele (`/roteador:roteador`,
  `/roteador:tarefas` e `/roteador:relatorios`). O nome curto chega ao modelo como texto comum.

### Alterado
- Agentes deste projeto: quatro especialistas em Rust (planejador, implementador, revisor e
  publicador) no lugar dos genéricos, com regras comuns em `.claude/regras-agentes-rust.md`.

## [0.8.0] — 2026-12-26

### Acrescentado
- Relatórios de tarefa: `roteador relatorio salvar|listar|buscar|mostrar` e `/relatorios`. Um arquivo
  curto por tarefa, com tópicos fixos, segredos mascarados e índice; `concluida` fecha a tarefa.
- Lembrete no `Stop`: se a tarefa mudou o repositório e não tem relatório, ele é pedido uma vez
  (`relatorios.lembrete`).
- Texto integral dos subagentes em `relatorios/brutos/`, inclusive o entregue por `SubagentHandback`.
- Aviso no início da sessão quando o motor e o plugin estão em versões diferentes.
- Pausa de 5 minutos do classificador após 3 falhas seguidas de rede ou do serviço.
- `classificador.exemplos`: exemplos do projeto na pergunta de nível.
- Retenção diária de tarefas, sessões e textos de subagentes (`retencao`).
- `roteador catalogo` e `decisoes.jsonl` mostram o que foi cortado pelo limite do classificador.

### Corrigido
- Máscara: `Authorization: Basic`, chaves do GitLab e do Google, nomes com sufixo
  (`AWS_SECRET_ACCESS_KEY`), `--password valor`, "a senha é valor" e valores entre aspas com espaços.
  As descrições da biblioteca também são mascaradas.
- Com o classificador fora, `#profundo` e a decisão da tarefa valem; antes, tudo caía para `rotina`.
- O relatório do subagente não se perde quando ele termina antes de ser ligado à tarefa.
- Depois de compactar ou de `/clear`, a instrução completa da skill volta a ser enviada.
- Limite que reabre dias depois (semanal) não é mais abandonado: `teto_horas` conta da reabertura.
- `quota_auto_resume_stale` e `quota_auto_resume_disabled` reagendam o verificador.

### Alterado
- O pedido ao subagente passa a exigir um relatório curto; entregável em texto continua inteiro.
- Exemplos da pergunta de nível sem tecnologia de um projeto específico.
- Lista de skills da sessão guardada em um arquivo por sessão (`catalogo_sessao/`).

## [0.7.0] — 2026-12-26

### Acrescentado
- Compactação automática da sessão coordenadora: `/roteador on` grava o limite do Claude Code para o
  Haiku (130 mil tokens), se a pessoa ainda não escolheu um. `/roteador compactar <tokens|auto>` muda.
- Compactação sem resumo (`roteador compactar`): o Jev dispensa saídas de ferramenta, relatórios de
  subagente e respostas longas que não importam mais; o resto continua palavra por palavra. Se não
  compensar ou falhar, vale o resumo do Claude Code. `/roteador compactador <jev|claude>` escolhe, e
  `compactacoes.jsonl` registra cada uma. Dispensa o plugin `fast-jev-compaction`, de onde vem o método.
- `hooks/compactar.mjs`: ponte sem lógica, porque o Claude Code só aceita trocar as mensagens a
  partir de um módulo JavaScript (requer Claude Code 2.1.287 ou mais novo; antes, vale o resumo).
- Resposta direta: no modo `on`, pergunta simples com a sessão pequena e já no modelo do nível é
  respondida nela mesma, sem subagente. `/roteador direto <tokens|on|off>` controla.
- Gancho `PreCompact`: o resumo da compactação preserva as tarefas abertas e os `agent_id`.
- Seção `economia` na configuração; `/roteador status` mostra os dois controles.

## [0.6.0] — 2026-12-25

### Acrescentado
- Descoberta automática de skills e agentes onde quer que estejam: locais do Claude Code (usuário,
  projeto e pastas-pai, plugins, organização), pastas do usuário (`catalogo.pastas`) e a lista da
  própria sessão, lida da transcrição.
- `roteador catalogo [--json]`: o que foi achado, de onde veio e o que ficou de fora.
- Escolha da skill em duas etapas, com releitura das três finalistas; bibliotecas com mais de 254
  skills são divididas em várias perguntas.
- `ROTEADOR_FORA_DO_CLASSIFICADOR` no `.env` tira skills do classificador em todos os projetos.
- `roteador avaliar` mostra o encaixe da skill e a chance de continuação.
- `$nome` aceita o nome curto de uma skill de plugin (`$pdf` para `anthropic-skills:pdf`).

### Alterado
- Skill carregada pelo Claude Code é indicada pela ferramenta Skill, e não por caminho.
- Agente que o Claude Code não carregou é lido do arquivo por um `general-purpose`, em vez de virar
  um `subagent_type` que não existe.
- `description` em bloco YAML (`>` ou `|`) ou em várias linhas é lida; antes chegava só o sinal.
- Skill com `disable-model-invocation`, de qualquer fonte, só é usada por pedido explícito (`$nome`).
- As duas consultas ao Jev dividem um prazo de 6 s desde o início do gancho, que o Claude Code mata
  aos 12 s.
- Skill herdada de outra mensagem que não existe mais nesta sessão deixa de ser indicada.
- A retomada após limite de uso mantém o papel de agente lido do arquivo.

### Removido
- Cache `catalogo.json`, que não percebia arquivo apagado.

## [0.5.0] — 2026-12-25

### Removido
- Todo o código Python do plugin (`python/`, `hooks/*.py`, `ferramentas/*.py`, `instalar/`),
  o `modelos/legado/` e as configurações de continuidade que nenhum código lia. Está no histórico do git.
- Opção `chave_classificador` do plugin: a chave fica só no `.env` (ou na variável de ambiente).
- `corpus/avaliar_casos.json` movido de `hooks/` para `corpus/` (casos do `roteador avaliar`).

### Alterado
- Ganchos passam por `hooks/roteador.sh`, que confere se o binário roda na máquina. Sem ele, saem com
  código 0 e o início da sessão mostra o aviso ao usuário (`systemMessage`; o stderr não aparecia).
- A regra pessoal do dono saiu do código: vem só de `regras.md` do projeto. O template `modelos/regras.md` está vazio.
- Textos injetados e mensagens não citam mais caminhos do monorepo nem `execucao.py`.
- `/roteador` e `/tarefas` chamam `roteador` pelo `PATH`, onde o Claude Code põe o `bin/` do plugin.
- Códigos de erro nos registros em português (`tempo_esgotado`, `rede_json_invalido`), no lugar dos nomes
  de exceção do motor antigo.
- `validar` e `stubs` seguem todas as fontes do catálogo; saiu a chave `catalogo.pasta`.
- Registros datados movidos para `docs/historico/`; guias em uso reescritos.
- CI só em Rust: formatação, clippy com avisos como erro, testes, corpus com o binário de release,
  kill switch, validação do plugin e binários para Linux (musl) e Windows.

### Acrescentado
- `roteador validar` e `roteador stubs` (biblioteca de skills), em Rust.
- Crate `ferramentas` (`roteador-ferramentas`): `corpus conferir|gravar`, `medir` e `troca --status|--reverter`.
- Raiz do plugin explícita: `CLAUDE_PLUGIN_ROOT`, depois `ROTEADOR_PLUGIN`.
- `roteador execucao --projeto <pasta>`: o comando injetado nas sessões funciona de qualquer pasta.
- Chave do classificador em `.env` (do projeto ou do usuário), criada pelo `instalar` com permissão 600 e
  fora do git. Sem ela, o início da sessão avisa e o `validar` reprova (`--sem-chave` no CI).
- `roteador avaliar`: calibração com o classificador real.
- `extensoes.execucao.pipeline`: branch, workflows, job de deploy e tag do `execucao verificar`.
- Release por tag `vX.Y.Z`, com pacotes prontos do plugin para Linux e Windows.
- `validar` avisa quando o projeto está sem regras.
- Testes de integração: corpus, biblioteca de skills, segundo projeto, execução e lançador dos ganchos.

### Segurança
- A chave do classificador só vai para `https://api.typesafe.ai`, e `chave_env` só aceita nomes `TYPESAFE_*` ou
  `ROTEADOR_*`: a configuração de um repositório clonado não desvia segredos. Outro endereço exige
  `ROTEADOR_JEV_URL` no ambiente ou no `.env` do usuário.

### Corrigido
- Corpus: as chaves do `esperado` com a data real faziam o teste falhar na virada do dia.
- `validar` e `stubs` aceitavam configuração inválida como se fosse vazia; agora reportam o erro e saem com 1.
- `execucao verificar` confundia `login` com `feature/login` na busca da branch remota.
- `skills_manuais`, o nome mais antigo de `skills_com_stub`, era ignorada na leitura da configuração v1.
- A continuidade usa o projeto em que cada sessão nasceu: o verificador de um projeto (ou o timer, sem
  projeto) passava os próprios caminhos à sessão retomada de outro.
- Windows, ou projeto aberto por link simbólico: nenhuma sessão era reconhecida como do projeto, e as regras
  do início, as tarefas e as execuções da continuidade ficavam de fora.
- `/roteador` e `/tarefas` depois de um `cd` valiam para a subpasta, não para o projeto.
- Entrega contínua ignorava a skill em `.claude/skills`.
- `troca --reverter` e `--status` levam em conta o drop-in do timer.
- Campo faltando na configuração era registrado como `chave_ausente`; agora é `config_incompleta`.
- Projeto só com `regras.md`, sem `config.json`, ficava sem regras em silêncio (lia o modelo vazio do plugin).

### Acrescentado
- Motor em Rust (`rust/`): crate `nucleo` (política, máscara, retorno interno, tarefas,
  configuração v2, datas) e crate `cli` (binário `roteador`) com `politica`, `tarefa`,
  `modo`, `status-linha`, `mascarar` e `versao`; mesmos arquivos e mesmo JSON do Python.
- `hook` inteiro em Rust, sem o motor Python: roteador (`UserPromptSubmit`, com
  classificador `gravado`, `regras` e HTTP por `ureq` 3 + rustls/`ring`) e continuidade
  (todos os outros eventos), com o mesmo JSON, os mesmos arquivos e a mesma trava do
  Python; `hook UserPromptSubmit` com p50 de 5,9 ms (Python: 72 ms). `execucao` e
  `config migrar` também nativos.
- `verificar` (agendador da continuidade, `claude -p` com prazo, trabalhador destacado,
  travas global e por sessão) e `instalar` (projeto, systemd, cron e schtasks) em Rust;
  nenhum comando delega mais ao Python. Ganchos do plugin pelo `bin/roteador`, com sonda
  `versao` e recuo para o Python.
- `ferramentas/paridade_arquivos.py`: compara byte a byte os arquivos gravados pelo
  `hook` nos dois motores e testa a concorrência Python × Rust na mesma trava.
- Paridade Python × Rust: `ferramentas/paridade_cli.py` e o corpus pelo binário; CI com
  jobs `rust`, `paridade` e `binarios` (musl e Windows, teste de tamanho < 6 MB).
- `ferramentas/medir_partida.py` e `ferramentas/simular_segundo_projeto.sh`.
- Kill switch no gancho e no verificador (`ROTEADOR_DESLIGADO=1` ou
  `~/.claude/roteador-desligado`).
- `instalar/trocar-ganchos-vps.sh`: troca reversível dos ganchos do VPS para o plugin
  (seco por padrão, backup com sha256, `--reverter`, `--status`); aplicada no VPS em
  2026-12-24 com `--sem-timer`.
- Comando `mascarar` no ponto de entrada Python.
- Documentação: migração do VPS, plano de porte do `hook`, simulação do segundo projeto,
  notas de clap, serde e ureq.

### Corrigido
- Paridade fina do Rust com o Python apontada na revisão: gatilhos sobrepostos, estado
  de tarefa desconhecido, separadores de linha do `splitlines`, motivo de falha não
  textual, pasta de estado padrão, `ROTEADOR_PYTHON` como pasta (interpretador em
  `ROTEADOR_PYTHON_BIN`), retentativa do rename no Windows.

## 0.4.0 — fase 4 (2026-12-24)

### Acrescentado
- Pacote `python/roteador_motor/` em camadas (`nucleo`, `portas`, `adaptadores`,
  `extensoes`), ponto de entrada único `python/entrada.py`, plugin (`.claude-plugin/`,
  `hooks/hooks.json`, `commands/`, `skills/roteador-uso/`), configuração v2 com migração
  v1→v2 e backup `.v1.bak`, `roteador instalar` (projeto e agendadores), corpus de 100
  casos sintéticos e verificador de camadas.

## 0.3.0 — fase 3 (2026-12-24)

### Acrescentado
- Identidade de tarefa `T-AAAAMMDD-NNNN`: índice, escolha entre tarefas abertas
  (limiar 0,6), atalho `@T-…`, ligação de subagentes, `execucao.py --tarefa`, `/tarefas`
  e migração das execuções antigas (`T-migr-<slug>`).

## 0.2.0 — fase 2 (2026-12-24)

### Acrescentado
- Política v2, regras do dono no `SessionStart` com lembrete por mensagem, estado por
  sessão, `status-linha`, verificador com trabalhador destacado (no máximo 2) e timeout.

## 0.1.0 — fase 1 (2026-12-24)

### Corrigido
- Desacoplamento dos caminhos do monorepo (`ROTEADOR_HOME`, `ROTEADOR_ESTADO`,
  `ROTEADOR_CATALOGO`, `ROTEADOR_RAIZ` e afins) e remendos dos defeitos 1, 2, 5, 8,
  15/N2, 16 e N1 do plano 49.
