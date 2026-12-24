# Clonar e continuar o desenvolvimento

Guia curto para retomar o trabalho num PC a partir do remoto. O fluxo de branches
completo está em `docs/gitflow.md`; o progresso, em `docs/checklist.md`.

## 1. Clonar

```bash
git clone --branch dev https://github.com/pwlimaverde/roteador-claude.git
cd roteador-claude
```

O repositório é privado: o `git` precisa estar autenticado no GitHub (por exemplo,
`gh auth login`). A branch de trabalho é a `dev`; a `main` só recebe `release/*` e
`hotfix/*` e ainda está no esqueleto inicial (nenhuma versão publicada).

Só a `main` e a `dev` estão no remoto. As branches `feature/*` antigas já foram
mescladas na `dev` com `--no-ff`, então o histórico delas está todo na `dev`.

## 2. Trabalhar numa feature

```bash
git switch dev && git pull --ff-only
git switch -c feature/<assunto>
# ... commits pequenos em pt-br: feat:, fix:, docs:, chore:, refactor:, test:
git switch dev && git merge --no-ff feature/<assunto>
git push origin dev
```

Nada de `push --force` nem de commit direto na `main`.

## 3. Rodar os testes

Faça isso no PC, que tem recursos. **Nunca** compile nem rode a suíte no VPS de
produção: ele tem 2 vCPU e um `cargo build` disputa memória com as stacks no ar.

Python (3.10 ou superior, a mesma matriz do CI; só biblioteca padrão):

```bash
python3 -I -m unittest discover -s hooks -p 'test_*.py'
python3 ferramentas/corpus.py conferir
python3 ferramentas/checar_camadas.py
```

No Windows, troque `python3` por `python` (ou `py -3`).

Rust (1.89 ou superior):

```bash
cd rust
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
```

A paridade entre os motores e a medição de partida estão na seção "Verificação" do
`README.md`. O CI (`.github/workflows/ci.yml`) roda o mesmo conjunto, mais os builds
musl e Windows (artefatos `roteador` e `roteador.exe`) a cada push na `dev`.

## 4. Remote Control no VPS (`claude-rc-roteador`)

No VPS existe a unit `claude-rc-roteador.service`, que serve uma sessão do Claude Code
sobre a cópia deste repositório em `/opt/smartcore/ops/roteador-claude` (detalhes em
`docs/remote-control.md`). Ela roda como root, sem pedir confirmação.

Regras para usar as duas cópias sem perder trabalho:

- Não deixe duas sessões editando os mesmos arquivos na mesma pasta ao mesmo tempo
  (por exemplo, a sessão remota e uma sessão SSH no VPS).
- Antes de começar no PC, confira que a cópia do VPS não tem alteração pendente e que
  a `dev` dela está publicada. Ao terminar no PC, publique a `dev` e, no VPS, rode
  `git pull --ff-only` antes de voltar a usar a sessão remota.
- A troca dos ganchos do VPS foi aplicada em 2026-12-24 (`docs/migracao-vps.md`): as
  sessões da pasta `smart-agent-config` usam este plugin, com o binário em
  `/opt/smartcore/ops/roteador-claude/bin/roteador`. Um `git pull` aqui muda os ganchos
  ativos na próxima sessão; depois de mudar código Rust, gere o binário de novo e
  troque-o de forma atômica (cópia + `mv`). Reverter: `instalar/trocar-ganchos-vps.sh
  --reverter`; desligar na hora: `touch ~/.claude/roteador-desligado`.

## 5. O que falta

Os itens abertos ficam em `docs/checklist.md` (caixas `[ ]` e `[~]`). Hoje, em resumo:

- O porte para Rust está concluído (nenhum comando delega ao Python). Para conferir no
  PC, o binário precisa estar em `bin/` do plugin (o `instalar` acha `modelos/` por lá):
  ```bash
  cargo build --release --manifest-path rust/Cargo.toml
  mkdir -p bin && cp rust/target/release/roteador bin/roteador
  B=bin/roteador
  python3 ferramentas/corpus.py conferir --motor "$B"              # 100/100
  python3 ferramentas/paridade_arquivos.py "$B" --concorrencia 12  # 79/79 e 29/29
  python3 ferramentas/paridade_cli.py "$PWD/$B"                    # 43/43
  python3 ferramentas/medir_partida.py "$B" --python               # hook p50 < 10 ms
  ```
  No Windows, a trava do Python é `msvcrt.locking` sobre o byte 0 e a do Rust é o
  `File::try_lock` (`LockFileEx` sobre o arquivo inteiro); as faixas se sobrepõem, então
  devem se excluir, mas isso só foi provado no Linux: rodar o
  `paridade_arquivos.py --concorrencia 12` no PC antes de usar o binário lá;
- M5.6, aposentadoria do motor Python: não aprovado; depende de 2 semanas de observação
  a partir de 2026-12-24, da troca do timer para `bin/roteador verificar` e do dono;
- plano 49 atualizado na cópia do monorepo;
- uma revisão única sobre o repositório inteiro antes da primeira tag.

Licença: nenhuma enquanto o repositório for privado (decisão do dono, D62).
