---
type: skill
name: Security Audit
description: Review code for security weaknesses. Use when Reviewing how the classifier key and other secrets are handled, Checking untrusted hook input or repository config, or Auditing external process calls
skillSlug: security-audit
phases: [R, V]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---
## Workflow

1. Map untrusted inputs: hook events, repository config, skill and agent files, classifier responses
2. Follow the classifier key from where it is read to where it is sent
3. Look for injection (command arguments, shell, file paths)
4. Verify input validation and sanitization
5. Check for sensitive data exposure
6. Review dependency security
7. Document findings with severity

## Project-Specific Checks

- Chave do classificador só vai para `https://api.typesafe.ai`; outro endereço exige `ROTEADOR_JEV_URL` no ambiente ou no `.env` do usuário, nunca a configuração do repositório (`rust/cli/src/segredos.rs`)
- `.env` fora do git e sem leitura para outros usuários (o `roteador validar` reprova os dois casos)
- Texto do usuário passa por `mascarar` (`rust/nucleo/src/mascarar.rs`) antes de ir para log, estado ou rede
- Erro de rede vira código curto, sem o corpo da resposta
- Estado e log privados: arquivos com modo 600 no Unix
- Slug e id de tarefa validados antes de virar nome de arquivo (`slug_valido`, `tarefas::valido`)
- Processos externos (`git`, `gh`, `claude`) recebem argumentos separados, sem montar linha de shell; a exceção é o agendador (`rust/cli/src/instalar.rs`), que monta texto e precisa de `aspas_shell` em todo valor
- `unsafe` proibido no workspace

## Quality Bar

- Never trust user input nor a cloned repository
- Prove the finding with a test or a concrete input
- Never print a real key or token while reproducing
- Document findings with clear severity levels
