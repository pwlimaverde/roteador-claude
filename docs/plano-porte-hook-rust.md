# Plano de porte do `hook` para Rust (pendência do M5.2)

## Estado em 2026-12-24 (branch `feature/hook-rust-completo`, mesclada na `dev`)

O binário `roteador` faz **todos os comandos em Rust**, sem chamar o motor Python: o
`hook` (roteador no `UserPromptSubmit` e continuidade nos outros eventos), `verificar`
(agendador da continuidade, que lança `claude -p`), `instalar`, `politica`, `tarefa`,
`modo`, `status-linha`, `mascarar`, `execucao`, `config migrar` e `versao`. A tabela
abaixo é a medição do `hook`; as provas de `verificar` e `instalar` estão em
"H7 concluído".

Paridade (binário de release, motor Python falso no lugar do real, de modo que qualquer
delegação apareceria como diferença):

| Prova | Resultado |
|---|---|
| `ferramentas/corpus.py conferir --motor <bin>` (38 de política + 62 de gancho) | 100/100 |
| `ferramentas/paridade_arquivos.py <bin> --concorrencia 12` (corpus + extras: saída, código e cada arquivo gravado, byte a byte) | 79/79; 12/12 sessões com Python e Rust alternados na mesma trava, 0 erro |
| `ferramentas/paridade_cli.py <bin>` (tarefa, modo, status-linha, mascarar, falha, execucao, config) | 43/43 |
| `cargo test` | 27 (7 na CLI, 20 no núcleo), incluindo o HTTP do classificador contra servidor local falso |
| `python3 -I -m unittest discover -s hooks` (referência) | 269 OK |

Partida (`ferramentas/medir_partida.py <bin> --python --vezes 60`, p50 de 60 execuções
com o classificador `gravado`, sem rede, em `nice -n 19`, carga de 1,9 no VPS):

| Comando | Rust | Python |
|---|---|---|
| `hook UserPromptSubmit` | **5,9 ms** (p95 7,4) | 72,0 ms |
| `hook Stop` | 2,2 ms | 71,4 ms |
| `politica` | 2,3 ms | 42,1 ms |
| `status-linha` | 1,9 ms | 60,8 ms |

Com Jev, o gancho fica em torno de `p50(hook sem Jev) + p50(jev_ms)`: com a mediana real
de `jev_ms` = 254 ms (últimas 300 decisões do roteador do VPS), dá ~260 ms no Rust,
contra 327 ms de `gancho_ms` medidos no Python. O tempo da chamada de rede domina.

Binário de release glibc: 5,0 MB (o limite de 6 MB vale para o musl e é conferido no CI).

## Ordem de porte (cada passo com paridade verde antes do seguinte)

| Passo | O que portar | Estado | Commit |
|---|---|---|---|
| H1 | Estado da continuidade: `estado.json` e sessão, trava, log privado com rotação, caminhos vigiados e sinais | feito | `e10bd67` (base), `7075e92` |
| H2 | `CwdChanged`, `FileChanged` (despertar, código 2), `Stop`, `StopFailure` (limite, `pausada_limite`), `Notification` | feito | `7075e92` |
| H3 | `PreToolUse`/`PostToolUse` (`Agent`/`Task`) e `SubagentStop` | feito | `7075e92` |
| H4 | `SessionStart`: regras, relatórios pendentes com orçamento, execuções pendentes, `assumida` | feito | `7075e92` |
| H5 | Classificador: porta, `gravado`, `regras` e HTTP (`ureq` 3.6, rustls 0.23 com `ring`, `timeout_global`) | feito | `6659663` |
| H6 | `UserPromptSubmit` inteiro: catálogo, perguntas, atalhos, política, tarefa, estado por sessão, `decisoes.jsonl`, contexto injetado, status | feito | `c0a4f50` |
| H7 | `hook` sem delegação, `execucao`, `config migrar` | feito | `2cf034e`, `fe19934` (provas) |
| H7 | `verificar` e `instalar` | feito (nenhum comando delega) | ver "H7 concluído" |

Os commits de H1 a H6 agrupam arquivos por passo; o `main.rs` que declara os módulos
entra no commit de H7, então só a partir dele a árvore compila (D52).

## H7 concluído: `verificar` e `instalar` em Rust

Nenhum comando delega mais ao Python: o `Delegado` saiu do `main.rs` (D55 a D59).

- `verificar` (`rust/cli/src/verificador.rs`): seleção sob a trava global
  (`verificar.lock`, espera 0), recuperação de `retomando` com PID morto ou vencido, vagas
  (`max_retomadas_paralelas`), trabalhador destacado (o próprio binário com
  `verificar --sessao <sid>`, PID em `retomada_pid`, `oom_score_adj_trabalhador`) ou
  threads sob unit systemd com `KillMode` que mataria o filho, trava por sessão
  (`retomar-<sid>.lock`), `claude -p --resume` pela porta `Executor` (real com prazo,
  falso nos testes), relatório para a sessão original, sinal de despertar, reagendamento
  de execuções não encaminhadas e volta para o limite com o reset do texto.
- `instalar` (`rust/cli/src/instalar.rs`): projeto (`config.json`, `regras.md`,
  `.gitignore`) e os três agendadores (unit + timer do systemd, crontab, XML UTF-16 do
  schtasks), com `--aplicar` e `--remover-agendador`; o agendador grava o próprio binário.
- Provas: `cargo test` (40, com executor falso: retomada ok, seco, limite de novo, prazo,
  2 vagas e a 3ª esperando, trava global ocupada; executor real com prazo e captura);
  `ferramentas/paridade_arquivos.py` 79/79 casos de gancho + 29/29 de `verificar` (18,
  com um `claude` falso que grava argumentos, inclusive trabalhador destacado, fork com
  relatório, execução não encaminhada, carência de sessão interativa, kill switch) e
  `instalar` (11, sem `--aplicar`), concorrência 12/12; `paridade_cli.py` 43/43;
  simulação do segundo projeto com o binário; `hook UserPromptSubmit` p50 6,5 ms.
- Ganchos do plugin: `bin/roteador hook` quando o binário existe e responde a `versao`,
  Python como recuo (D60, D63). O timer segue no Python durante a observação; trocar
  para `<plugin>/bin/roteador verificar` é um passo do M5.6.
- Revisão `code-review` do H7: falha de escrita no `instalar` interrompe com código 1,
  sonda do binário no gancho, raiz do plugin com `bin/roteador` como link e sonda do
  script de troca com tratamento de erro (D63); `setsid` e abreviações do `argparse`
  ficam como diferenças conhecidas (D64). Merge 2c3da28.

## Estado final (2026-12-24)

- Porte concluído na `dev` publicada; nenhum comando delega ao Python.
- M5.5 aplicado no VPS: os ganchos das sessões da pasta `smart-agent-config` vêm do
  plugin (`bin/roteador hook`); os ganchos manuais saíram do settings global e o
  monorepo tirou `CwdChanged`/`FileChanged` do `settings.json` rastreado (79bfe6e2).
  Timer da continuidade inalterado (`--sem-timer`).
- Começa a contar a observação de 2 semanas do M5.6 (não aprovado; depende do dono).

## Critérios do fim do porte e próximos marcos

Atingidos: os 62 casos de gancho em Rust puro; `paridade_cli.py` verde; `hook` sem Jev
p50 < 10 ms; binário musl < 6 MB com `ureq`. CI da `dev` (execução 51665601079, todos os
jobs verdes):

| Alvo | Tamanho | `hook UserPromptSubmit` p50 | `politica` p50 |
|---|---|---|---|
| `x86_64-unknown-linux-musl` | 5,06 MB | 4,4 ms | 1,1 ms |
| `x86_64-pc-windows-msvc` | 4,68 MB | 15,2 ms | 7,3 ms |

No Windows, até a `politica`, que quase não faz nada, leva 7,3 ms: é o custo de criar
processo no runner. O critério de 10 ms foi definido e medido no Linux e não foi mudado.
Se o PC Windows passar de 10 ms, a causa provável é a criação do processo, e não o
motor.

O `hooks/hooks.json` já usa `${CLAUDE_PLUGIN_ROOT}/bin/roteador hook` e o M5.5 foi
aplicado em 2026-12-24; o prazo do M5.6 conta a partir daí. O `verificar` do timer segue
no Python durante a observação.

## Riscos e cuidados

- **Textos injetados:** os blocos de regra e de delegação são contrato do corpus e hoje
  estão duplicados em `hooks/roteador.py` e `rust/cli/src/roteador.rs`. Qualquer mudança
  de texto precisa ir aos dois até o M5.6; o corpus e a paridade de arquivos acusam a
  divergência.
- **Datas:** `relogio.rs` usa `jiff` 1.1 para o fuso local e IANA (lê o tzdb do sistema,
  D48), no formato `isoformat(timespec="seconds")` do Python.
- **Trava e gravação atômica:** mesma `flock` (`File::try_lock`) e mesma gravação
  atômica (D38); provadas com 12 sessões alternando os dois motores na mesma trava.
- **Pânico:** `panic = "abort"` no release; o `hook` instala um gancho de pânico que
  registra `erro_interno` no `log.jsonl` e sai com 0, como o `except Exception` do
  Python.
- **TLS:** provedor `ring` (D51), binário de 5,0 MB.
