# ureq (cliente HTTP do classificador)

- Versão travada: **ureq 3.6.0**, sem features padrão: `rustls-no-provider`,
  `rustls-webpki-roots` e `json`; o provedor TLS é o `ring`, pela dependência `rustls`.
- Fonte conferida: Context7 `/algesten/ureq` (README e `src/config.rs`), em 2026-12-24.

Uso em `rust/cli/src/classificador.rs` (síncrono, sem tokio):

- `timeout_global` é o prazo de ponta a ponta (DNS até o fim da leitura do corpo).
- 4xx/5xx viram `Err` por padrão: contam como falha do classificador, e a decisão de
  segurança é aplicada.
- `ring` em vez de `aws-lc-rs`: build musl/Windows mais simples e binário abaixo de 6 MB
  (limite conferido no CI).
