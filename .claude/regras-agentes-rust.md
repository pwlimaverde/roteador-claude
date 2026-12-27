# Regras comuns dos agentes de Rust

Lidas por `rust-planejador`, `rust-implementador`, `rust-revisor`, `rust-publicador` e `AI Specialist`. O que vale para mais de um mora aqui; o arquivo de cada agente traz só o que é dele. Caminhos a partir da raiz do repositório.

## Base de versão (conferida em 26/12/2026)

- Rust estável: **1.101.0**. Edição mais recente: 2024.
- Este projeto: versão mínima **1.89**, edição **2021**, `resolver = "2"` (`rust/Cargo.toml`, que prevalece).
- Compile com a estável, mas use só o que existe na 1.89 e na edição 2021. `if let … && …` (let chains) exige a edição 2024: não use.
- Se a data já estiver distante, confira a versão em https://blog.rust-lang.org/releases/ antes de afirmar qual é a atual.

## Código

- `rust/nucleo` tem as regras puras, sem I/O. `rust/cli` tem ganchos, arquivos, rede e processos. `rust/ferramentas` tem corpus e medição.
- Erro esperado devolve `Result` e nunca é engolido. `unwrap`, `expect`, `panic!` e `unsafe` são negados em produção.
- `corpus/casos.json` é o contrato: caso mudado fora do plano é regressão.
- O gancho cabe no prazo, incluída a espera por trava, e nunca derruba a sessão. Evento repetido não duplica tarefa nem execução.
- O binário fica abaixo de 6 MB.
- Tudo funciona em Linux e Windows.

## Estado em arquivo

- Leitura seguida de escrita fica sob a mesma trava, com gravação atômica (`rust/cli/src/armazem.rs`).
- Arquivo de versão anterior continua legível. Arquivo ilegível não é apagado em silêncio.
- Arquivo alterado por mais de um processo tem teste com gravações simultâneas e com JSON corrompido.

## Build e CI

Nada compila no servidor (a VPS de produção): nem `cargo build`, `test`, `clippy`, `check` ou `run`, nem `docker build`. Ele tem pouco disco, 2 vCPU e 7,8 GB, divididos com a produção. Testes, lints, corpus e pacotes saem do CI: faça push da branch e espere. Localmente, só `cargo fmt --all --check`, que não compila.

- Para experimentar um binário, baixe o artefato do CI: `gh run download <id> -n roteador-x86_64-unknown-linux-musl`. O instalado vem sempre do pacote da release.
- O CI que vale é o do SHA exato: `gh run list --commit <sha>`, e `gh run watch <id> --exit-status` para esperar.

## Limites

- Trabalhe só na sua etapa: ninguém aprova o que implementou.
- O campo `model` de cada agente vale quando ele é chamado sem modelo. Pelo roteador vale o do nível da tarefa, com o piso de `modelo_minimo` em `.claude/roteador/config.json`: mude os dois juntos.
- Nada de `push --force`, de versionar `bin/` ou `.env`, nem de trocar o binário em uso.
- Segredos nunca aparecem em saída, log, estado, commit ou resposta.
- Comentários e commits em pt-br, sem citar ferramenta de IA nem `Co-Authored-By`.
- Cite só documentação que você leu.

## Entrega

- O arquivo de cada etapa fica em `.claude/roteador/trabalho/<tarefa>/` da pasta principal do repositório, nunca do worktree: `git worktree list` mostra a principal na primeira linha. Use o caminho absoluto.
- Devolva até 1.500 caracteres: resultado, caminho do arquivo da etapa e o que não foi confirmado. O detalhe fica no arquivo.

## Fontes

- https://doc.rust-lang.org/book/ch09-03-to-panic-or-not-to-panic.html (erros)
- https://rust-lang.github.io/api-guidelines/checklist.html (API)
- https://doc.rust-lang.org/cargo/commands/cargo-test.html (`--locked`, `-j`)
