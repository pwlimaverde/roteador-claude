---
type: skill
name: Entrega Continua
description: Pipeline ponta a ponta de mudança de código, do pedido ao merge na dev e ao relatório final, sem paradas manuais e com retomada; anexada pelo roteador, fora do Jev.
skillSlug: entrega-continua
phases: [E, V, C]
trigger: roteador
generated: 2026-12-06
status: filled
---

# Entrega contínua (ponta a ponta)

Fluxo de branches: `docs/gitflow.md`. O roteador anexa esta skill quando a extensão
`entrega_continua` está ativa em `.claude/roteador/config.json` e o entregável é código
(modo `on`), ou quando já há execução em andamento. Neste projeto a extensão está
desligada: use a skill por pedido explícito. Ela **não substitui** a skill escolhida pelo Jev (bug,
teste, planejamento…): é o trilho por onde essa skill entrega.

## Regra de ouro

Do pedido ao merge na `dev`, **nada de parar para pedir validação ao dono**. A única
decisão humana é publicar uma versão, depois do merge na `dev`. Dúvida técnica vai a
um subagente de pesquisa (general-purpose): adote a opção mais robusta e registre o
motivo em uma linha.

**Proibido em qualquer passo**: criar ou enviar tag `vX.Y.Z` (dispara o `release.yml`),
commit direto ou merge na `main` sem pedido do dono, `push --force`, versionar o binário
(`bin/`) ou um `.env`, trocar o binário em uso no VPS. No VPS não faça build de
release nem rode a suíte: **o ciclo de validação é o CI** (exceção: teste filtrado, em
`.claude/regras-agentes-rust.md`).

## Estado e retomada

Toda execução tem um slug (kebab-case) e um arquivo de estado em
`.claude/roteador/execucao/`. Todos os comandos partem da raiz do repositório (no
Windows, `bin/roteador.exe`); de outra pasta, acrescente `--projeto <raiz>` depois de
`execucao`:

```bash
X="bin/roteador execucao"
$X iniciar <slug> --pedido "<pedido>" --branch feature/<slug> --especialista "<tipo>" --modelo <modelo> --session-id <sessão>
$X passo <slug> <passo> [--sha <head>] [--merge-sha <sha>] [--run-ci-branch <id>] ...
$X verificar <slug>    # antes de agir numa retomada: confere git/GitHub e avança o que já aconteceu
$X pendentes
$X grupo <slug> <grupo> --especialista "<tipo>" --modelo <modelo>   # entregas de um mesmo subagente
$X retomada <slug> --especialista "<tipo>" --modelo <modelo> --sessao <id>   # 1ª ação do subagente reaberto
```

- **Um slug por branch.** Plano com fatias em branches separadas: um `iniciar` por fatia
  (`<plano>-f1`, `<plano>-f2`…) e o mesmo `grupo` em todas. Um registro só para o plano
  inteiro fica preso na primeira fatia e esconde o andamento das outras.
- Grave o passo **logo depois de concluí-lo e antes de começar o próximo**.
- Numa retomada (mensagem `[continuidade]`, sessão nova, subagente novo): rode
  `pendentes` e `verificar <slug>` e continue do `proximo_passo`. **Nunca** refaça
  push, merge ou espera de CI já comprovados.
- Subagente aberto por uma retomada automática: a **primeira** ação é `retomada <slug>`
  para cada slug que conduz; sem esse registro a continuidade considera a execução não
  encaminhada e tenta de novo. Quem conduz várias entregas de um plano registra o `grupo`
  ao iniciar, para a retomada abrir um subagente só.
- A fonte da verdade é o git e o GitHub; o arquivo é o índice.

## Pipeline

| # | Passo (`passo`) | O que fazer | Antes de agir (idempotência) |
|---|---|---|---|
| 1 | `planejado` | Plano pela skill indicada (`feature-breakdown`; grande: `plan-restructuring` + PREVC) | plano já existe? |
| 2 | `branch_criada` | `git switch -c feature/<slug>` a partir da `dev` atualizada (o CI roda no push de `feature/**`, `release/**` e `hotfix/**`; outro prefixo fica sem CI) | `git ls-remote --heads origin <branch>`; `git rev-parse --verify <branch>` |
| 3 | `implementado` | Código + testes; commits em pt-br, sem autorreferência; comentários em pt-br | `git log dev..HEAD` |
| 4 | `push` (`--sha`) | `git push -u origin <branch>` | `git rev-parse origin/<branch>` = head |
| 5 | `ci_branch` (`--run-ci-branch`) | Esperar o `ci.yml` da branch em background (`gh run watch <id>`) | `gh run list --branch <branch> --commit <sha>` |
| 6 | `review` (`--review-sha --achados-abertos`) | Review do diff com `.context/skills/code-review/SKILL.md` (não a `/code-review` nativa); corrigir os achados verificados e voltar ao passo 4 | review do head atual já feito? |
| 7 | `merge` (`--merge-sha`) | `git switch dev && git pull --ff-only && git merge --no-ff <branch> && git push origin dev` | `git merge-base --is-ancestor <head> origin/dev` (já mesclado: pule) |
| 8 | `ci_dev` (`--run-ci-dev`) | Esperar o `ci.yml` da `dev` | run do merge ou de um descendente |
| 9 | `deploy_dev` | Nada a fazer: o projeto não tem deploy (`workflow_deploy: null`) | `verificar` dispensa a etapa quando o CI da `dev` está verde |
| 10 | `relatorio` | Relatório final (abaixo); a situação vira `aguardando_dono` | já entregue? |

### CI vermelho (passos 5 e 8)

1. Leia `gh run view <id> --log-failed` (só as linhas relevantes; mascare segredos).
2. Corrija na mesma branch (bug: siga `.context/skills/bug-investigation/SKILL.md`),
   registre `$X passo <slug> push --sha <novo> --tentativa-ci` e volte ao passo 5.
3. **No máximo 3 tentativas.** Na quarta falha o estado vira `bloqueado`: pare a
   tarefa e relate ao dono com o log resumido e mascarado, o que foi tentado e a
   hipótese atual.
4. **Nunca** desligue teste, use `#[ignore]`, baixe cobertura nem pule passo do CI.

### Run cancelado não é falha

`cancelled` não conta como tentativa: vale o run **verde de um commit descendente** (`git merge-base --is-ancestor <nosso> <dele>`).
Sem descendente verde, `gh run rerun <id>`.

## Relatório final (passo 10)

**Entregue** exige as três condições:

1. CI verde na `dev` para o `merge_sha` ou um descendente;
2. code-review do último head sem achados verificados abertos;
3. `CHANGELOG.md` e documentação atualizados quando o comportamento mudou.

O relatório traz: o que mudou (arquivos), SHAs (head e merge), links dos runs de CI,
riscos e o que o dono deve testar. Merge na `dev` não atualiza o binário em uso: diga
isso quando a mudança for no motor. Publicar versão (`release/X.Y.Z`, merge na `main` e
tag `vX.Y.Z`) é decisão do dono.

Se alguma condição não se aplica, diga qual e por quê. Se alguma falhou, o relatório é
de bloqueio, não de entrega.
