# clap (CLI do motor Rust)

- Versão travada: **4.6.10** (`rust/Cargo.lock`; requisito `clap = "4"`, feature `derive`).
- Fonte conferida: Context7 `/websites/rs_clap_clap` (docs.rs, `_derive`), em 2026-12-24.

Uso no repositório (`rust/cli/src/main.rs`):

- `#[derive(Parser)]` na raiz e `#[derive(Subcommand)]` nos comandos; nomes em
  kebab-case por padrão (`StatusLinha` vira `status-linha`).
- `#[command(subcommand)] acao: Option<AcaoTarefa>`: subcomando opcional (`roteador tarefa`
  sem ação = `listar`, como o Python).
- `#[command(external_subcommand)] Delegado(Vec<String>)`: tudo o que ainda não foi
  portado (`hook`, `execucao`, `verificar`, `instalar`, `config`) é repassado ao motor
  Python com os mesmos argumentos.
