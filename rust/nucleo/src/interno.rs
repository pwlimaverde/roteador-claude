//! Mensagens que não são pedido do dono (N3): espelha `nucleo/interno.py`.

/// Prefixo da instrução que a continuidade manda ao retomar uma sessão parada.
pub const MARCA_CONTINUIDADE: &str = "[continuidade]";

/// Início do "prompt" que o Claude Code entrega sem ser pedido do usuário.
pub const PREFIXOS_RETORNO_INTERNO: [&str; 4] = [
    "<agent-message",
    "<task-notification",
    "[Subagent hand-back]",
    "<cross-session-message",
];

/// Tipo da mensagem interna.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipoInterno {
    RetornoInterno,
    Continuidade,
}

/// `RetornoInterno`, `Continuidade` ou `None` (pedido do dono).
pub fn tipo_interno(prompt: &str) -> Option<TipoInterno> {
    let texto = prompt.trim_start();
    if PREFIXOS_RETORNO_INTERNO
        .iter()
        .any(|p| texto.starts_with(p))
    {
        Some(TipoInterno::RetornoInterno)
    } else if texto.starts_with(MARCA_CONTINUIDADE) {
        Some(TipoInterno::Continuidade)
    } else {
        None
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn reconhece_os_prefixos() {
        assert_eq!(
            tipo_interno("  <task-notification>x"),
            Some(TipoInterno::RetornoInterno)
        );
        assert_eq!(
            tipo_interno("[continuidade] Retomada"),
            Some(TipoInterno::Continuidade)
        );
        assert_eq!(tipo_interno("cria o endpoint"), None);
    }
}
