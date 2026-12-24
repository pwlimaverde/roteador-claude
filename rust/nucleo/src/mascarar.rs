//! Regras de segredo: espelha `nucleo/mascarar.py`, na mesma ordem.

use regex::Regex;
use std::sync::OnceLock;

fn padroes() -> &'static [(Regex, &'static str)] {
    static PADROES: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    PADROES.get_or_init(|| {
        let fontes: [(&str, &'static str); 9] = [
            (r"-----BEGIN[\s\S]*?-----END[^-]*-----", "<chave-pem>"),
            (
                r"(?i)\b(?:postgres(?:ql)?|redis|rediss|mysql|mongodb(?:\+srv)?|amqp)://\S+",
                "<url-banco>",
            ),
            (
                r"(?i)\bhttps?://[^\s/@]+:[^\s/@]+@\S+",
                "<url-com-credencial>",
            ),
            (
                r"\b(?:sk-|ghp_|gho_|ghs_|github_pat_|xox[abp]-|AKIA)[A-Za-z0-9_\-]{10,}",
                "<token>",
            ),
            // Só `chave=valor`/`chave: valor`: "trocar a senha do usuário" fica intacto.
            (
                r"(?i)\b(api[_-]?key|token|secret|senha|password|passwd)\s*[:=]\s*\S+",
                "${1}=<segredo>",
            ),
            (r"(?i)\bbearer\s+\S+", "Bearer <segredo>"),
            (r"\b[\w.+-]+@[\w-]+(?:\.[\w-]+)+\b", "<usuario@host>"),
            (r"\b\d{1,3}(?:\.\d{1,3}){3}(?::\d+)?\b", "<ip>"),
            (r"\b[A-Za-z0-9_\-]{40,}\b", "<valor-longo>"),
        ];
        // Padrões fixos e testados: uma falha aqui é erro de programação, não de entrada.
        fontes
            .iter()
            .filter_map(|(p, t)| Regex::new(p).ok().map(|r| (r, *t)))
            .collect()
    })
}

/// Remove o que parece segredo antes de sair da máquina ou ir para o log.
pub fn mascarar(texto: &str) -> String {
    let mut saida = texto.to_string();
    for (padrao, troca) in padroes() {
        saida = padrao.replace_all(&saida, *troca).into_owned();
    }
    saida
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn todos_os_padroes_compilam() {
        assert_eq!(padroes().len(), 9);
    }

    #[test]
    fn mascara_como_o_python() {
        assert_eq!(
            mascarar("usa o token=abc123 no header"),
            "usa o token=<segredo> no header"
        );
        assert_eq!(
            mascarar("trocar a senha do usuário"),
            "trocar a senha do usuário"
        );
        assert_eq!(
            mascarar("conecta em postgres://u:s@h:5432/b"),
            "conecta em <url-banco>"
        );
        assert_eq!(
            mascarar("fulano@exemplo.com no 10.0.0.5"),
            "<usuario@host> no <ip>"
        );
        assert_eq!(mascarar("Bearer abcdefghijkl"), "Bearer <segredo>");
    }
}
