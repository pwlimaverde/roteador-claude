---
type: agent
name: Security Auditor
description: Identify security vulnerabilities
agentType: security-auditor
phases: [R, V]
generated: 2026-05-29
status: filled
scaffoldVersion: "2.0.0"
---

## Responsibilities

- Verificar que a chave do classificador só vai para o endereço permitido e nunca aparece em saída ou log.
- Verificar o mascaramento de segredos (`rust/nucleo/src/mascarar.rs`) antes de gravar ou enviar texto.
- Verificar que configuração de repositório clonado não desvia a chave nem executa comando.
- Garantir que nenhum segredo está hardcoded.

## Security Checklist

- [ ] `.env` fora do git e com permissão restrita
- [ ] Segredos somente em variáveis de ambiente ou `.env`
- [ ] Logs e estado sem segredos
- [ ] Entradas dos ganchos tratadas como não confiáveis
- [ ] Caminhos de arquivo validados
- [ ] HTTPS/TLS nas chamadas externas

## Available Skills

| Skill | Description |
|-------|-------------|
| [security-audit](../../.context/skills/security-audit/SKILL.md) | Revisar vulnerabilidades |
