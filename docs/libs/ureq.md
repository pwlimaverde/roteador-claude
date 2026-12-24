# ureq (cliente HTTP do classificador; previsto para o porte do `hook`)

- Versão prevista: **ureq 3.x** com `rustls` (padrão, provedor `aws-lc-rs`, raízes
  webpki embutidas) e a feature `json`. **Ainda não é dependência**: só entra quando o
  `hook` for portado (hoje o binário delega o `hook` ao motor Python, que chama o Jev).
- Fonte conferida: Context7 `/algesten/ureq` (README e `src/config.rs`), em 2026-12-24.

API a usar (sem tokio; síncrona):

```rust
let agente: ureq::Agent = ureq::Agent::config_builder()
    .timeout_global(Some(Duration::from_millis(timeout_ms)))
    .build()
    .into();
let resposta: serde_json::Value = agente.post(url)
    .header("Authorization", &format!("Bearer {chave}"))
    .send_json(&corpo)?
    .body_mut()
    .read_json()?;
```

- `timeout_global` é o prazo de ponta a ponta (DNS até o fim da leitura do corpo).
- 4xx/5xx viram `Err` por padrão: tratar como falha do classificador (`decisao_de_falha`).
- Avaliar o custo do `aws-lc-rs` no build musl/Windows; alternativa `ring` se o tamanho
  passar de 6 MB.
