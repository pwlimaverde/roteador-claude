# Plano de porte do `hook` para Rust (pendência do M5.2)

## Estado em 2026-12-24 (branch `feature/hook-rust-completo`, mesclada na `dev`)

O binário `roteador` faz **todo o `hook` em Rust**, sem chamar o motor Python: roteador
(`UserPromptSubmit`) e continuidade (todos os outros eventos), além de `politica`,
`tarefa`, `modo`, `status-linha`, `mascarar`, `execucao`, `config migrar` e `versao`.
Continuam delegados ao `python/entrada.py`, com o mesmo stdin, só **`verificar`** (o
agendador da continuidade, que lança `claude -p`) e **`instalar`**. Nenhum dos dois roda
no caminho do gancho.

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
| H7 | `verificar` e `instalar` | **pendente** (delegados) | ver abaixo |

Os commits de H1 a H6 agrupam arquivos por passo; o `main.rs` que declara os módulos
entra no commit de H7, então só a partir dele a árvore compila (D52).

## O que falta do H7 (passos executáveis)

Nenhum dos dois está no caminho do gancho; o ganho é poder aposentar o Python (M5.6),
não tempo de resposta.

### `verificar` (agendador da continuidade)

Origem: `hooks/continuidade.py` 1368-1892 (`localizar_claude`, `executar_retomada`,
`verificar`, `_verificar`, `_retomar_em_threads`, `_retomar_com_trava`, `_soltar_pid`,
`retomar`, `ajustar_oom`, `lancar_trabalhador`, `unidade_systemd`, `modo_de_lancamento`,
`_tratar`, `_apos_falha`, `_reagendar_encaminhamento`, `_voltar_para_limite`) e
`python/entrada.py` `comando_verificar` (`--seco`, `--sessao`).

1. Criar `rust/cli/src/verificador.rs` reaproveitando o que já existe em
   `continuidade.rs` (estado travado, `registrar_log`, `processo_vivo`, sinais,
   `devolver_pendentes`, `sessoes_a_sinalizar`, `instrucao`).
2. Porta `Executor` para o `claude -p --resume`: adaptador real com
   `std::process::Command` e prazo (`timeout_retomada_min`, matar o grupo ao vencer) e
   adaptador falso que lê a resposta de um arquivo, como o executor falso dos testes
   Python (`hooks/test_continuidade_retomada.py`).
3. Trabalhador destacado: o próprio binário com `verificar --retomar <sid>`
   (`setsid` via `std::os::unix::process::CommandExt::process_group(0)`; no Windows
   `creation_flags` DETACHED|NEW_GROUP|NO_WINDOW), no máximo `max_retomadas_paralelas`
   (padrão 2), PID gravado em `retomada_pid`, `oom_score_adj_trabalhador`.
4. Trava global `TRAVA_VERIFICACAO` com espera 0 e trava por sessão `retomar-<sid>.lock`
   (`armazem::travar`, já compatível com a `flock` do Python).
5. Paridade: estender `ferramentas/paridade_arquivos.py` com casos de `verificar --seco`
   e `verificar` com executor falso (estado em `limite` vencido, `retomando` com PID
   morto, vagas esgotadas), comparando saída, `estado.json` e `log.jsonl` (normalizando
   `em` e PIDs). Reescrever os cenários de `test_continuidade_retomada.py` como casos.
6. Só então trocar o `ExecStart` do timer para `roteador verificar` (VPS, M5.5).

### `instalar` (agendadores)

Origem: `python/instalar.py` (165 linhas) e
`python/roteador_motor/adaptadores/agendadores.py` (158 linhas: systemd, cron, schtasks).

1. `rust/cli/src/instalar.rs`: mesmos argumentos (`--projeto`, `--agendador`, `--seco`,
   etc.), gerando os mesmos arquivos de unit/timer, linha de cron e XML do schtasks.
2. Paridade: instalação em diretório temporário (`HOME` e `CLAUDE_CONFIG_DIR`
   falsos, `--seco` ou agendador falso que só grava os arquivos) com os dois motores e
   comparação byte a byte, como em `hooks/test_fase4.py`.
3. Nunca chamar `systemctl`/`crontab`/`schtasks` reais nos testes.

Ao fechar os dois: tirar o `Delegado` do `main.rs` e o motor falso do CI passa a valer
para a CLI inteira.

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

Depois disso, o `hooks/hooks.json` troca para `${CLAUDE_PLUGIN_ROOT}/bin/roteador hook`
(M5.5, segunda etapa, com aprovação do dono) e começa a contar o prazo do M5.6. O
`verificar` pode seguir no Python durante a semana de observação.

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
