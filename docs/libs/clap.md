# clap (CLI do motor e das ferramentas)

- Versão travada: **4.6.10** (`rust/Cargo.lock`; requisito `clap = "4"`, feature `derive`).
- Fonte conferida: Context7 `/websites/rs_clap_clap` (docs.rs, `_derive`), em 2026-12-24.

Uso no repositório (`rust/cli/src/main.rs`, `rust/ferramentas/src/main.rs`):

- `#[derive(Parser)]` na raiz e `#[derive(Subcommand)]` nos comandos; nomes em
  kebab-case por padrão (`StatusLinha` vira `status-linha`).
- `#[command(subcommand)] acao: Option<AcaoTarefa>`: subcomando opcional (`roteador tarefa`
  sem ação = `listar`).
- `execucao` e `instalar` recebem os argumentos restantes e os interpretam no próprio módulo.
