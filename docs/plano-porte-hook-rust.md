# Plano de porte do `hook` para Rust (pendência do M5.2)

Estado em 2026-12-24: o binário `roteador` faz em Rust `politica`, `tarefa`, `modo`,
`status-linha`, `mascarar` e `versao`. No `hook`, faz em Rust só o que não tem efeito
colateral: kill switch, evento sem nome e evento fora da lista. Esses casos medem
p50 2,1 ms, contra 45,7 ms no Python, e os 2 casos de corpus correspondentes passam
sem o motor Python (o CI prova com um motor Python falso que denunciaria a delegação). Todo o resto do `hook`, além de `execucao`, `verificar`, `config` e
`instalar`, vai para o `python/entrada.py`, que recebe o mesmo stdin.

## Por que não coube nesta etapa

Qualquer evento com `session_id` grava o estado da continuidade
(`~/.claude/roteador-continuidade/estado.json`, sob trava): cria a sessão, registra
atividade, histórico, limite, relatórios e despertares. O `UserPromptSubmit` ainda junta
o roteador inteiro: catálogo, classificador, política, tarefa, regras e contexto
injetado. São 139 funções e cerca de 3.400 linhas em `hooks/roteador.py` e
`hooks/continuidade.py`, e o corpus confere textos exatos e o estado gravado. Um porte
pela metade, que gravasse parte do estado em Rust e parte em Python, seria pior do que a
delegação inteira. Por isso a decisão foi fechar só a fatia verificável (D47).

## Ordem de porte (cada passo com paridade verde antes do seguinte)

| Passo | O que portar | Módulos Python de origem | Paridade prevista |
|---|---|---|---|
| H1 | Estado da continuidade: tipos de `estado.json` e da sessão (`nova_sessao`), trava `estado_travado`, log privado `registrar_log` (rotação sob trava), `caminhos_vigiados` e sinais | `continuidade.py` (estado, log, sinais), `adaptadores/armazem_arquivos.py` | casos `gancho-cwd-changed`, `gancho-file-changed-sem-sinal` em Rust puro; teste de concorrência Python × Rust na mesma trava |
| H2 | Eventos só de continuidade: `CwdChanged`, `FileChanged` (com despertar e código 2), `Stop`, `StopFailure` (limite, `pausada_limite` da tarefa), `Notification` | `continuidade.ao_evento` e auxiliares (`confirmar_relatorios`, `despertar_recente`, limite) | casos de `Stop`, `StopFailure` (3), `Notification`, `FileChanged` |
| H3 | Ligação de subagente: `PreToolUse`/`PostToolUse` (`Agent`/`Task`) e `SubagentStop` | `continuidade` (despacho), `tarefas.ligar_subagente`/`parar_subagente` (núcleo já em Rust) | casos de `PreToolUse`, `PostToolUse` (2), `SubagentStop` |
| H4 | `SessionStart`: regras do projeto (`regras.md`), relatórios pendentes com orçamento, execuções pendentes, `assumida` | `roteador.regras_para_sessao`, `continuidade._para_a_original`, `execucao` (leitura) | casos de `SessionStart` (4) |
| H5 | Classificador: porta + adaptador HTTP com `ureq` 3 (rustls, `timeout_global`, `send_json`/`read_json`; ver `docs/libs/ureq.md`) e adaptador `gravado` (`ROTEADOR_RESPOSTAS`) | `adaptadores/classificador_*.py` | o adaptador gravado deixa o corpus rodar sem rede; teste de unidade do HTTP com um servidor local falso |
| H6 | `UserPromptSubmit`: catálogo (dotcontext e `.claude`), perguntas, atalhos (`>>`, comando, `@T-…`, retorno interno), política (já em Rust), escolha de tarefa, estado por sessão, registro em `decisoes.jsonl`, contexto injetado (delegação, caminho, regra, entrega contínua), linha de status | `roteador.py`, `extensoes/`, `adaptadores/catalogo*.py` | os 45 casos de `UserPromptSubmit` em Rust puro; `paridade_cli.py` com `status-linha` depois de uma decisão |
| H7 | `execucao`, `verificar` (trabalhador destacado, no máximo 2, timeout), `config migrar`, `instalar` (agendadores) | `execucao.py`, `continuidade.verificar/retomar`, `python/instalar.py`, `adaptadores/agendador*.py` | `test_execucao.py` e `test_fase4.py` reescritos como testes de paridade de CLI (saída + arquivos); instalação em diretório temporário com os dois motores |

Critérios do fim do porte: os 62 casos de gancho em Rust puro, sem `ROTEADOR_PYTHON_ENTRADA`;
`paridade_cli.py` verde; `medir_partida.py` com o `hook` sem Jev p50 < 10 ms;
binário musl < 6 MB com `ureq`. Só então o `hooks/hooks.json` troca para
`${CLAUDE_PLUGIN_ROOT}/bin/roteador hook` (M5.5, segunda etapa, com aprovação do dono)
e começa a contar o prazo do M5.6.

## Riscos e cuidados

- **Textos injetados:** os blocos de regra e de delegação são contrato do corpus.
  Para não haver duas cópias divergentes, levá-los para arquivos de modelo lidos pelos
  dois motores (em vez de constantes em código).
- **Datas:** o Python usa `datetime.isoformat(timespec="seconds")`. O núcleo Rust já
  reproduz esse formato (`tempo.rs`); manter um teste de ida e volta por formato.
- **Trava e gravação atômica:** mesma trava `flock` e mesma gravação atômica de hoje
  (D38). Os dois motores vão conviver durante a semana de observação.
- **Tamanho:** o `aws-lc-rs` do rustls pode pesar no musl. Se passar de 6 MB, usar o
  provedor `ring`.
