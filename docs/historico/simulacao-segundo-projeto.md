# Simulação do segundo projeto (plano 49, fase 6)

Não há segundo projeto real. A instalação foi simulada num diretório temporário
novo (`mktemp -d`, fora do repositório e apagado no fim), com o script
reprodutível `ferramentas/simular_segundo_projeto.sh`.

- Data: 2026-12-24, no servidor do dono, que é de **produção**: o script foi rodado
  de fora com `TMPDIR=<pasta temporária> nice -n 19 bash ferramentas/simular_segundo_projeto.sh`,
  só com processos de usuário (nada de systemd, containers ou estado real). Em
  máquina compartilhada, rode do mesmo jeito.
- Classificador: `ROTEADOR_CLASSIFICADOR=gravado` (respostas escritas pelo script);
  sem rede, sem chave.
- Isolamento: o script descarta toda variável `ROTEADOR_*` herdada do shell, e `HOME`,
  `CLAUDE_CONFIG_DIR`, estado da continuidade e unit do agendador ficam todos dentro
  do diretório temporário (resolvido com `pwd -P`; recusado se cair dentro do
  repositório). No fim ele confere que o `git status` do repositório não mudou.
  `ROTEADOR_SIM_MANTER=1` mantém o diretório e imprime o caminho no stderr.

## Cenário

1. Projeto novo com `git init`, **sem dotcontext**, e catálogo mínimo em `.claude/`
   (skill `revisar-codigo`, agente `backend`).
2. `roteador instalar --projeto <tmp>/meu-app --agendador systemd --destino-agendador <tmp>/units`
   (sem `--aplicar`: só grava a unit e o timer).
3. `SessionStart` → regras do projeto injetadas.
4. Primeira mensagem (modo `on`) → tarefa nova `T-AAAAMMDD-0001`, roteada.
5. Segunda mensagem ("ok, pode seguir") → a escolha do classificador retoma a mesma
   tarefa (motivo `escolha`), sem criar outra.
6. `tarefa listar`, `status-linha` e `tarefa fechar`.
7. Conferência do que fica versionável no projeto.

## Resultado

Rodado com os dois motores: `bash ferramentas/simular_segundo_projeto.sh` (Python) e
`bash ferramentas/simular_segundo_projeto.sh <binário Rust>` (comandos pelo binário,
`hook` delegado). **Os dois terminaram em `SIMULAÇÃO OK`.**

Saída (motor Python; caminhos temporários trocados por `<tmp>`):

```text

== 1. instalar
gravado  <tmp>/meu-app/.claude/roteador/config.json
gravado  <tmp>/meu-app/.claude/roteador/regras.md
gravado  <tmp>/meu-app/.claude/roteador/.gitignore
catálogo: claude
no Claude Code (uma vez por projeto):
  claude plugin marketplace add <repositório do roteador>
  claude plugin install roteador@roteador-claude --scope project
gravado  <tmp>/units/roteador-continuidade.service
gravado  <tmp>/units/roteador-continuidade.timer
para ativar: systemctl daemon-reload
para ativar: systemctl enable --now roteador-continuidade.timer
   unit: roteador-continuidade.service
   unit: roteador-continuidade.timer
   fontes do catálogo: ['claude']

== 2. início de sessão (regras injetadas)
   additionalContext com as regras do projeto: ok

== 3. primeira mensagem: tarefa nova, roteada
   tarefa: T-20261224-0001 · modelo: sonnet · especialista: backend

== 4. segunda mensagem: retomada da mesma tarefa
   retomou T-20261224-0001 · motivo: escolha · retomar: True

== 5. comandos (python)
   T-20261224-0001 · em_andamento · backend · há 0 min · cria o endpoint de exportação de pedidos
   [SIM]   roteador: simples 0.90 → backend (Haiku) · skill: —
     "estado": "concluida",

== 6. só configuração e regras versionáveis no projeto
   versionáveis: .claude/roteador/.gitignore .claude/roteador/config.json .claude/roteador/regras.md 

== 7. nada fora do diretório temporário
   repositório intacto; estado só em <tmp>

SIMULAÇÃO OK
```

## Observações

- O instalador detectou corretamente o catálogo só de `.claude/` (`fontes: ['claude']`).
- O `.gitignore` gerado fica em `.claude/roteador/` e deixa versionar só
  `config.json`, `regras.md` e o próprio `.gitignore`; tarefas, sessões, decisões,
  modo e status ficam ignorados (conferido com `git check-ignore`).
- A primeira versão do script mandava os eventos sem `cwd`, e o `SessionStart` não
  injetava as regras: a continuidade só injeta em sessão dentro do projeto. O Claude
  Code sempre manda `cwd` na entrada dos ganchos, então o defeito era do script
  (corrigido), não do motor.
- Os passos que dependem do Claude Code real (`claude plugin marketplace add` e
  `plugin install --scope project`) não foram simulados: o instalador só os imprime.
