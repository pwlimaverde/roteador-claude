---
type: skill
name: Plan Restructuring
description: Etapa final de um planejamento já existente. Confere o plano contra a documentação atual das bibliotecas (docs/libs/ primeiro, Context7 se faltar) e dos serviços externos, reestrutura as fases com registro e sigilo e grava o plano em .context/plans/ pronto para o workflow PREVC. Não cria plano do zero.
skillSlug: plan-restructuring
phases: [P]
skills: [feature-breakdown]
trigger: manual
generated: 2026-05-31
status: filled
scaffoldVersion: "2.0.0"
---

# Plan Restructuring Skill

## Quando Usar

Use **sempre como etapa FINAL** de qualquer planejamento, depois que o plano
inicial já existe. O objetivo duplo é:

1. Validar e corrigir o plano contra a documentação **atual** das libs e
   serviços externos envolvidos (evitando APIs/sintaxe/endpoints desatualizados).
2. **Normalizar** a origem do plano para um formato único e rastreável,
   independente de onde o plano nasceu.

> **Central de libs local primeiro.** O projeto mantém documentação curada das
> bibliotecas em `docs/libs/<lib>.md` (hoje `clap`, `serde` e `ureq`). Essa é a
> **fonte preferencial** para libs: cada doc traz a versão travada e a fonte
> conferida, com a data. **Sempre cheque a central antes de gastar
> Context7** — ele só entra quando o doc local não existe ou está
> desatualizado/vencido, e o resultado realimenta a central.

NÃO é para criar o plano do zero — para isso use `/plan` / `feature-breakdown`.

## Requisito Transversal: Registro e Sigilo

> Nenhum plano está completo se não disser, para cada etapa que toca código, **o que
> fica registrado e o que não pode vazar**.

O plano reestruturado **deve** tornar explícitos, em cada fase/etapa que cria ou
altera comportamento, os três eixos abaixo.

1. **Registro** — em qual log a decisão ou falha aparece (`decisoes.jsonl`,
   `compactacoes.jsonl`, `execucao/log.jsonl` ou o `log.jsonl` da continuidade), com
   que campos e com qual código curto de erro.
2. **Estado gravado** — que arquivo a etapa lê e escreve, se precisa de trava
   (leitura seguida de escrita), escrita atômica e o que acontece se o JSON estiver
   ilegível.
3. **Sanitização / não-vazamento** — confirmação de que a etapa **não grava nem
   envia** segredos: texto do usuário passa por `mascarar` e a chave do classificador
   nunca aparece em saída, log ou estado.

Esses três eixos entram no **levantamento** (etapa 1, como "Grupo C" abaixo),
são **exigidos do subagente `opus`** na reestruturação (etapa 4) e **verificados**
no checklist final.

## Origem do Plano (qualquer uma é tratada igual)

O plano-base pode vir de três lugares; todos seguem o **mesmo** procedimento:

- **(a) Só na conversa** — plano elaborado na sessão atual, ainda não salvo.
- **(b) Em `docs/planejamento/`** — ex.: `docs/planejamento/49-plano-roteador-modular.md`.
- **(c) Já em `.context/plans/`** — plano avulso a ser canonizado.

Em todos os casos, o conteúdo-base é a **entrada** e o resultado é a estrutura
padronizada descrita abaixo.

## Estrutura de Saída Padronizada

Para cada plano, cria-se um **diretório próprio** dentro de `.context/plans/`:

**Durante a execução** (plano ativo):

```
.context/plans/
├── {feature}.md                          # plano CANÔNICO do MCP (frontmatter PREVC + fases)
└── {feature}/                            # diretório de artefatos detalhados
    ├── info_aux_{feature}.md             # documentação coletada (libs + serviços externos)
    └── plano_completo_{feature}.md       # plano reestruturado detalhado (verdade técnica)
```

**Após a conclusão** (plano arquivado — ver etapa 7):

```
.context/plans/
└── archive/
    └── {feature}/                        # pasta inteira movida para cá
        ├── {feature}.md                  # canônico consolidado dentro da pasta
        ├── info_aux_{feature}.md
        └── plano_completo_{feature}.md
```

- `{feature}` é um slug kebab-case (ex.: `refatoracao-modular-atendimento`).
- O **plano canônico** (`{feature}.md`) é leve: frontmatter de fases PREVC e
  ponteiros para os dois arquivos detalhados. É ele que o MCP linka ao workflow.
- O **plano completo** (`{feature}/plano_completo_{feature}.md`) carrega o
  detalhamento técnico, etapas e exemplos de código.
- O `info_aux_{feature}.md` é a referência permanente de docs externas,
  consultável durante toda a implementação.
- Na execução o canônico fica **fora** da pasta (o MCP resolve por slug em
  `.context/plans/{slug}.md`); só ao concluir ele é consolidado **dentro** da
  pasta, que então migra para `archive/`.

## Estratégia de Modelos (automática via subagentes)

A skill **não** troca o modelo da sua sessão. Delega cada etapa pesada a um
subagente com modelo fixo, via ferramenta `Agent` (parâmetro `model`):

| Etapa | Trabalho | Executor | Modelo |
|-------|----------|----------|--------|
| 1. Normalização + levantamento | Identifica origem, slug, libs, serviços | Sessão principal | (atual) |
| 2a. Triagem da central local | Lê `docs/libs/` e classifica cada lib (usar local / atualizar / criar) | Sessão principal | (atual) |
| 2b. Docs de libs (packages) | Context7 — **só** para libs sem doc local válido; atualiza a central | Subagente(s) paralelos | `haiku` |
| 2c. Docs de serviços externos | WebSearch + WebFetch — coleta | Subagente(s) paralelos | `haiku` |
| 3. Consolidar info_aux | Gravar `{feature}/info_aux_{feature}.md` | Sessão principal | (atual) |
| 4. Reestruturação | Plano completo detalhado | Subagente | `opus` |
| 5. Canonização MCP | scaffoldPlan + workflow-init + link | Sessão principal | (atual) |
| 7. Arquivamento | Consolidar na pasta + mover p/ archive | Sessão principal | (atual) |

## Etapas

### 1. Normalização da Origem + Levantamento (sessão principal)

1. **Identifique a origem** (a/b/c acima) e obtenha o conteúdo-base.
2. **Defina o slug `{feature}`** (kebab-case, descritivo, estável).
3. **Crie o diretório** de artefatos: `.context/plans/{feature}/`.
4. **Levante as dependências externas** em dois grupos:

#### Grupo A — Pacotes/Libs (gerenciados pelo projeto)

Cruze com os arquivos do workspace:

```bash
cat rust/Cargo.toml                                  # [workspace.dependencies]: requisito e features
grep -A1 '^name = "clap"' rust/Cargo.lock            # versão travada
```

Formato:

```
- clap (4)            -> subcomandos com derive
- serde_json (1.0.x)  -> preserve_order
- ureq (3.6.x)        -> timeout_global, erros por status
```

Para cada lib, anote **quais recursos/APIs específicos** o plano usa; na etapa
2a eles são procurados na central local (`docs/libs/<lib>.md`).

#### Grupo B — Serviços Externos e APIs de Terceiros

Identifique **qualquer coisa fora do código** com que o plano interage:

- **Classificador**: API da TypeSafe (Jev)
- **Claude Code**: eventos e saída dos ganchos, manifesto do plugin, transcrição
- **GitHub**: `gh` e GitHub Actions
- **Agendadores**: systemd, cron e schtasks

Para cada serviço anote: nome, URL base ou comando, recursos citados, tipo de
autenticação e versão. Formato:

```
- TypeSafe / Jev (https://api.typesafe.ai/v1/systemone)
    -> perguntas de escolha e de sim ou não
    -> Auth: chave em TYPESAFE_API_KEY (anote só o nome da variável)
- Claude Code (versão mínima exigida)
    -> eventos UserPromptSubmit, PreCompact
```

#### Grupo C — Registro e Sigilo (transversal, sempre)

Para **cada etapa do plano que cria/altera comportamento**, anote desde já:

- **Registro**: log, campos e código de erro.
- **Estado**: arquivos lidos e escritos, trava e escrita atômica.
- **Riscos de vazamento**: chave, texto do usuário e caminhos pessoais que a etapa
  manipula e como serão mascarados.

Esse levantamento alimenta o "Requisito Transversal" e é passado ao subagente
`opus` na etapa 4. Se uma etapa genuinamente não registra nada, escreva **"sem
registro"** explicitamente — a ausência deve ser intencional, não esquecimento.

### 2a. Triagem da Central Local de Libs (sessão principal)

**Antes de qualquer chamada ao Context7**, consulte a central local `docs/libs/`.
Para cada lib do Grupo A, abra `docs/libs/<lib>.md` e leia o cabeçalho (`Versão
travada` e `Fonte conferida`, com a data). Classifique a lib em um de três estados:

| Estado | Condição | Ação |
|--------|----------|------|
| **USAR LOCAL** | Doc existe, a versão bate com `rust/Cargo.lock`, a conferência é recente (≤ ~90 dias) e cobre os recursos/APIs que o plano usa | Reaproveita o conteúdo do doc local direto no `info_aux`. **Não** chama Context7. |
| **ATUALIZAR** | Doc existe mas a versão diverge do `rust/Cargo.lock`, a conferência está vencida ou não cobre os recursos que o plano precisa | Chama Context7 (etapa 2b) só para essa lib e **atualiza o doc local**. |
| **CRIAR** | Não existe `docs/libs/<lib>.md` | Chama Context7 (etapa 2b) e **cria** o doc local no formato dos existentes. |

Monte a lista de libs que seguem para o Context7 = (ATUALIZAR ∪ CRIAR). As libs
em USAR LOCAL **pulam** a etapa 2b — apenas registre, para o `info_aux`, o trecho
relevante do doc local e a referência (`docs/libs/<lib>.md`, com data).

> Regra de bom senso sobre frescor: trate a data de `Fonte conferida` como vencida se
> for anterior à última atualização conhecida da lib ou se ultrapassar ~90 dias.
> Na dúvida entre USAR LOCAL e ATUALIZAR, prefira ATUALIZAR (custa um Context7,
> mas mantém a central confiável).

### 2b. Docs de Libs — Context7 (subagentes `haiku` paralelos)

Para cada lib marcada como **ATUALIZAR** ou **CRIAR** na etapa 2a, dispare um
subagente barato. Faça as chamadas paralelas em uma única mensagem com vários
blocos `Agent`. (Libs em **USAR LOCAL** não entram aqui.)

```
Agent({
  description: "Docs atuais de <lib>",
  subagent_type: "general-purpose",
  model: "haiku",
  prompt: `
    Use o MCP context7 para coletar a documentação ATUAL da biblioteca <lib>
    (versão <versão>), focando APENAS nestes recursos: <lista de APIs/recursos>.

    Passos:
    1. resolve-library-id com o nome oficial da lib (formato /org/project; se a
       versão for conhecida, prefira /org/project/versão).
    2. query-docs com esse library ID e uma query específica por recurso.
    3. NÃO despeje a doc inteira. Retorne resumo objetivo:
       - Assinaturas/sintaxe ATUAIS dos recursos pedidos (com mini-exemplo).
       - APIs depreciadas/removidas relevantes ao plano.
       - Breaking changes que afetem a implementação.
       - O library ID usado (rastreabilidade).
    Seja conciso. Relatório em Português.

    4. ATUALIZE A CENTRAL LOCAL: grave/atualize docs/libs/<lib>.md no formato dos
       docs existentes (Versão travada, Fonte conferida com a data de hoje e o uso
       no código, com o caminho do arquivo). Se o arquivo já existia (caso
       ATUALIZAR), preserve o que segue válido e só corrija o que mudou.
  `
})
```

> Assim a central local fica progressivamente mais completa e confiável: cada
> reestruturação que toca uma lib desatualizada/ausente deixa o doc curado para
> as próximas vezes (e para os agentes de implementação).

### 2c. Docs de Serviços Externos — WebSearch/WebFetch (subagentes `haiku` paralelos)

Para cada serviço do Grupo B, dispare um subagente barato **em paralelo** com os
da 2b. Foco: endpoints, exemplos de código e formas corretas de acesso —
especialmente para o que o Context7 não indexa.

```
Agent({
  description: "Docs atuais de <serviço externo>",
  subagent_type: "general-purpose",
  model: "haiku",
  prompt: `
    Colete documentação ATUAL e exemplos práticos do serviço:
    <nome> (URL base: <url>, versão: <versão se conhecida>)

    Endpoints/recursos de interesse: <lista do Grupo B>

    Estratégia:
    1. WebFetch direto na doc oficial se a URL for conhecida (README GitHub,
       docs.servico.com, swagger/openapi).
    2. Senão, WebSearch:
       "<serviço> API <versão> <endpoint> documentation"
       "<serviço> <endpoint> example curl"
    3. Para cada endpoint/recurso colete:
       - URL completa (método HTTP + path)
       - Headers obrigatórios (auth, Content-Type…)
       - Body da requisição (schema/exemplo)
       - Resposta (campos relevantes)
       - Exemplo funcional (curl ou linha de comando)
       - Erros comuns e tratamento
       - Limitações (rate limit, tamanho máximo…)
    4. Note breaking changes recentes (changelog/release notes) que afetem os
       endpoints do plano.
    5. Priorize fontes oficiais: repo GitHub, doc publicada, OpenAPI/Swagger.

    Relatório estruturado em Português, com seções por endpoint/recurso e snippets
    de código funcionais. Seja detalhado — vira material de implementação.
  `
})
```

Colete os relatórios de todos os subagentes (2b + 2c) antes de seguir.

### 3. Consolidar `info_aux.md` (sessão principal)

Consolide em `.context/plans/{feature}/info_aux_{feature}.md`: os trechos das
libs **USAR LOCAL** (extraídos da central na etapa 2a), os relatórios das libs
que passaram pelo Context7 (2b) e os relatórios de serviços externos (2c). Para
libs vindas da central, cite a fonte (`docs/libs/<lib>.md`, com a data da
conferência).

```markdown
# Documentação Auxiliar — {Nome do Plano}

> Gerado em: {data}
> Plano canônico: `.context/plans/{feature}.md`
> Plano completo: `.context/plans/{feature}/plano_completo_{feature}.md`

## Bibliotecas
### {lib} ({versão})
{doc local (2a) ou relatório da etapa 2b}

## Serviços Externos
### {nome do serviço} ({versão/URL base})
#### Autenticação
{como autenticar}
#### Endpoints
##### `METHOD /path/endpoint`
- **Descrição / Headers / Body / Resposta**
- **Exemplo:**
  ```bash
  # comando funcional
  ```
- **Erros comuns / Limitações**

## Notas Gerais
{breaking changes, gotchas, limitações}
```

### 4. Reestruturação — Plano Completo (subagente `opus`)

Dispare **um** subagente caro, passando o conteúdo-base + o caminho do `info_aux`.
Ele devolve o plano completo reestruturado.

```
Agent({
  description: "Reestruturar plano completo com docs atuais",
  subagent_type: "general-purpose",
  model: "opus",
  prompt: `
    REESTRUTURE um plano de implementação usando docs ATUAIS de libs e serviços
    externos. Comunique-se em Português.

    Plano base (origem: conversa / docs/planejamento / .context):
    <conteúdo-base>

    Documentação auxiliar (libs + serviços externos):
    <conteúdo de .context/plans/{feature}/info_aux_{feature}.md>

    Tarefas:
    1. Compare cada passo do plano com a documentação atual.
    2. Corrija o uso das bibliotecas: APIs depreciadas/removidas, assinaturas
       erradas, features do Cargo, padrões que mudaram de versão.
    3. Confira a versão mínima do Rust do workspace (rust-version).
    4. Corrija integrações externas: endpoints incorretos, headers faltando,
       formatos de body errados, autenticação desatualizada.
    5. Enriqueça as etapas de integração com exemplos de código atualizados
       extraídos do info_aux.
    6. Respeite a arquitetura (README.md e docs/decisoes.md): rust/nucleo puro,
       I/O em rust/cli, contrato em corpus/casos.json.
       Não invente libs novas sem necessidade.
    7. REGISTRO E SIGILO: para CADA etapa que cria/altera comportamento, detalhe:
         a) Registro: log, campos e código curto de erro.
         b) Estado: arquivos lidos e escritos, trava, escrita atômica e o que
            acontece com JSON ilegível.
         c) Sanitização: confirme que a etapa NÃO grava nem envia segredos; texto
            do usuário passa por `mascarar`.
       Se uma etapa não registrar nada, declare "sem registro" de forma
       intencional. Use o levantamento do Grupo C do info_aux.
    8. Adicione seção "Correções aplicadas": o que mudou, por quê e a fonte.
    9. Adicione, em cada fase, uma sub-seção "Registro & Sigilo" com os
       três eixos (a/b/c) resolvidos para aquela fase.

    Devolva o PLANO COMPLETO reestruturado em markdown, pronto para salvar.
  `
})
```

Salve o retorno em `.context/plans/{feature}/plano_completo_{feature}.md`.

### 5. Canonização no MCP dotcontext (sessão principal)

Com `info_aux.md` e `plano_completo.md` prontos, crie o plano **canônico** e
prepare o workflow para implementação:

1. **Scaffold do plano canônico** (gera `.context/plans/{feature}.md`):

   ```
   context({ action: "scaffoldPlan", planName: "{feature}",
             title: "<título>", summary: "<resumo do objetivo>", autoFill: false })
   ```

2. **Edite o plano canônico** gerado para:
   - Referenciar os artefatos detalhados:
     `.context/plans/{feature}/plano_completo_{feature}.md` e
     `.context/plans/{feature}/info_aux_{feature}.md`.
   - Transcrever as **fases** definidas na etapa 4 para o frontmatter PREVC
     (id, name, prevc, agent, status) — espelhando o formato dos planos canônicos
     existentes em `.context/plans/`.

3. **Inicialize o workflow PREVC** (escolha a escala pela complexidade):

   ```
   workflow-init({ name: "{feature}", scale: "MEDIUM|LARGE",
                   description: "<descrição p/ detecção de escala>" })
   ```

4. **Linke o plano ao workflow**:

   ```
   plan({ action: "link", planSlug: "{feature}" })
   ```

5. **Avance o workflow para implementação** (fase E), registrando os outputs:

   ```
   workflow-advance({ outputs: [
     ".context/plans/{feature}.md",
     ".context/plans/{feature}/plano_completo_{feature}.md",
     ".context/plans/{feature}/info_aux_{feature}.md"
   ]})
   ```

   Repita `workflow-advance` conforme os gates (P→R→E) até a fase de execução,
   ou use `workflow-manage({ action: "setAutonomous", enabled: true })` se o
   fluxo for autônomo.

6. **Sincronize o tracking com o markdown** do plano canônico:

   ```
   plan({ action: "syncMarkdown", planSlug: "{feature}" })
   ```

### 6. Fechamento da Reestruturação (sessão principal)

1. Mostre ao usuário um resumo das **correções aplicadas** (seção da etapa 4).
2. Confirme a estrutura final criada (plano canônico + diretório de artefatos).
3. Se a origem era `docs/planejamento/`, deixe claro que a fonte da verdade agora é
   o plano canônico em `.context/plans/` (o arquivo de origem vira histórico).

> A partir daqui o plano fica **ativo** com o canônico FORA da pasta (necessário
> para o MCP resolvê-lo por slug durante a execução). A etapa 7 só é disparada
> quando o plano é **concluído**.

### 7. Arquivamento na Conclusão (sessão principal)

Dispare esta etapa **apenas quando o plano for concluído** (todas as fases PREVC
fechadas / workflow finalizado). O objetivo é manter tudo de um plano junto.

1. **Marque o plano como concluído** no MCP (se ainda não estiver):

   ```
   plan({ action: "updatePhase", planSlug: "{feature}", phaseId: "<última>", status: "completed" })
   plan({ action: "syncMarkdown", planSlug: "{feature}" })
   ```

2. **Consolide o canônico DENTRO da pasta** — mova `{feature}.md` para
   `{feature}/`:

   ```bash
   git mv .context/plans/{feature}.md .context/plans/{feature}/{feature}.md
   ```

3. **Mova a pasta inteira para `archive/`**:

   ```bash
   mkdir -p .context/plans/archive
   git mv .context/plans/{feature} .context/plans/archive/{feature}
   ```

   Resultado final:

   ```
   .context/plans/archive/{feature}/
   ├── {feature}.md
   ├── info_aux_{feature}.md
   └── plano_completo_{feature}.md
   ```

4. **Use `git mv`** (não `mv` cru) para preservar histórico. Se algum arquivo não
   estiver versionado, mova com a ferramenta de arquivos normalmente.
5. Confirme ao usuário que o plano foi arquivado com todos os artefatos juntos.

> Observação: como o canônico saiu de `.context/plans/{feature}.md`, o MCP não o
> resolverá mais por slug — o que é o comportamento esperado para um plano
> arquivado/inativo.

## Checklist

- [ ] Origem do plano identificada (conversa / docs/planejamento / .context) e conteúdo-base obtido.
- [ ] Slug `{feature}` definido e diretório `.context/plans/{feature}/` criado.
- [ ] Grupo A (bibliotecas) levantado com as versões de `rust/Cargo.lock`.
- [ ] Grupo B (serviços externos) levantado com endpoints e tipo de auth.
- [ ] Grupo C (registro/sigilo) levantado: logs, arquivos de estado e riscos de vazamento por etapa.
- [ ] Central local `docs/libs/` consultada; cada lib classificada em USAR LOCAL / ATUALIZAR / CRIAR (etapa 2a).
- [ ] Context7 chamado **apenas** para libs ATUALIZAR/CRIAR (subagentes `haiku`); libs USAR LOCAL reaproveitadas da central.
- [ ] Docs locais em `docs/libs/<lib>.md` criados/atualizados (versão + data) para as libs que passaram pelo Context7.
- [ ] Docs de serviços externos coletados via WebSearch/WebFetch (subagentes `haiku`).
- [ ] `.context/plans/{feature}/info_aux_{feature}.md` consolidado e salvo.
- [ ] Plano completo reestruturado por `opus` salvo em `.context/plans/{feature}/plano_completo_{feature}.md`.
- [ ] Seção "Correções aplicadas" presente no plano completo.
- [ ] Cada fase do plano completo tem sub-seção "Registro & Sigilo" com os três eixos resolvidos (registro, estado, sanitização).
- [ ] Plano canônico `.context/plans/{feature}.md` criado via `scaffoldPlan` e referenciando os artefatos.
- [ ] Fases PREVC transcritas no frontmatter do plano canônico.
- [ ] `workflow-init` + `plan link` executados; workflow avançado para implementação (E).
- [ ] Tracking sincronizado (`plan syncMarkdown`).
- [ ] (Na conclusão) Canônico movido para dentro da pasta e pasta inteira movida para `.context/plans/archive/{feature}/` via `git mv`.
