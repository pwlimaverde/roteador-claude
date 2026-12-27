# Fluxo de branches (gitflow)

Este repositório segue o gitflow. O remoto é `origin`
(`github.com/pwlimaverde/roteador-claude`, público) e a branch padrão é a `dev`.

## Branches permanentes

| Branch | Papel |
|---|---|
| `main` | Versões publicadas. Cada versão recebe uma tag `vX.Y.Z`. Nunca recebe commit direto. |
| `dev` | Integração. Todo trabalho novo entra aqui antes de virar versão. |

## Branches temporárias

| Branch | Sai de | Volta para | Observação |
|---|---|---|---|
| `feature/<nome>` | `dev` | `dev` | Mesclada com `git merge --no-ff`, para o histórico mostrar o bloco da feature. |
| `release/X.Y.Z` | `dev` | `main` e `dev` | Só ajustes finais (versão, documentação, correções). A tag `vX.Y.Z` é criada no merge em `main`. |
| `hotfix/X.Y.Z` | `main` | `main` e `dev` | Correção urgente de uma versão publicada; recebe a tag `vX.Y.Z` no merge em `main`. |

Depois do merge, a branch temporária pode ser apagada; o histórico fica na
branch de destino graças ao `--no-ff`.

## Passo a passo de uma feature

```bash
git switch dev && git pull --ff-only
git switch -c feature/minha-mudanca
# ... commits pequenos ...
git switch dev
git merge --no-ff feature/minha-mudanca
git push origin dev
```

## Regras

- Nunca commitar direto em `main`; ela só recebe merges de `release/*` e `hotfix/*`.
- Nunca usar `push --force` nem reescrever histórico já publicado.
- Mensagens de commit em pt-br, no estilo `feat:`, `fix:`, `docs:`, `chore:`,
  `refactor:`, `test:`, sem menção a ferramenta, modelo ou autoria automática.
- Nada de segredos, logs de sessão ou estado de execução no repositório (ver `.gitignore`).
