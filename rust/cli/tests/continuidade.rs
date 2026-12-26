//! Notificações da retomada nativa: a sessão só sai de `limite` quando a retomada aconteceu.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod apoio;

use apoio::Projeto;
use serde_json::{json, Value};
use std::fs;

#[test]
fn retomada_nativa_perdida_reagenda_o_verificador() {
    for tipo in ["quota_auto_resume_stale", "quota_auto_resume_disabled"] {
        let p = Projeto::novo();
        p.evento("StopFailure", json!({"error": "rate_limit"}));
        let arq = p.base().join("continuidade/estado.json");
        let ler = || -> Value { serde_json::from_str(&fs::read_to_string(&arq).unwrap()).unwrap() };
        let mut v = ler();
        v["sessoes"]["s1"]["proxima_verificacao"] = json!("2099-01-01T00:00:00+00:00");
        fs::write(&arq, v.to_string()).unwrap();
        p.evento("Notification", json!({"notification_type": tipo}));
        let s = ler()["sessoes"]["s1"].clone();
        assert_eq!(s["situacao"], "limite");
        assert!(!s["proxima_verificacao"]
            .as_str()
            .unwrap()
            .starts_with("2099"));
        let historico = s["historico"].as_array().unwrap();
        assert_eq!(historico.last().unwrap()["evento"], tipo);
    }
}
