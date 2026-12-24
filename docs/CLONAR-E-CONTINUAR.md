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
musl e Windows, mas ainda não teve a primeira execução no GitHub.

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
- A troca dos ganchos do VPS (`instalar/trocar-ganchos-vps.sh`) não foi executada e
  depende de aprovação do dono (`docs/migracao-vps.md`).

## 5. O que falta

Os itens abertos ficam em `docs/checklist.md` (caixas `[ ]` e `[~]`). Hoje, em resumo:

- `verificar` e `instalar` em Rust (os únicos comandos ainda delegados ao Python; o
  `hook` inteiro já é Rust). Passos exatos em `docs/plano-porte-hook-rust.md`, seção
  "O que falta do H7". Para conferir o estado no PC:
  ```bash
  cargo build --release --manifest-path rust/Cargo.toml
  B=rust/target/release/roteador
  python3 ferramentas/corpus.py conferir --motor "$B"          # 100/100
  python3 ferramentas/paridade_arquivos.py "$B" --concorrencia 12  # 79/79
  python3 ferramentas/paridade_cli.py "$B"                     # 43/43
  python3 ferramentas/medir_partida.py "$B" --python           # hook p50 < 10 ms
  ```
  No Windows, a trava do Python é `msvcrt.locking` sobre o byte 0 e a do Rust é o
  `File::try_lock` (`LockFileEx` sobre o arquivo inteiro); as faixas se sobrepõem, então
  devem se excluir, mas isso só foi provado no Linux: rodar o
  `paridade_arquivos.py --concorrencia 12` no PC antes da troca dos ganchos lá;
- primeira execução do CI no GitHub (builds musl e Windows, paridade);
- troca dos ganchos no VPS e o commit no monorepo que tira `CwdChanged`/`FileChanged`
  do `settings.json` rastreado (pendentes de aprovação do dono);
- aposentadoria do motor Python (depende do porte e da troca);
- LICENSE (licença ainda não escolhida pelo dono);
- plano 49 atualizado na cópia do monorepo;
- uma revisão única sobre o repositório inteiro antes da primeira tag.
