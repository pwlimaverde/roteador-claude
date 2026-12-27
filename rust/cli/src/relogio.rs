//! Relógio e fuso: "agora" em segundos UTC, hora local e o
//! horário de reset escrito no texto do limite (`reset_do_texto`).
//!
//! O fuso local vem do sistema pelo `jiff` (respeita `TZ`); o fuso nomeado
//! ("America/Sao_Paulo") vem do tzdb do sistema.

use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use jiff::{Span, Timestamp};
use regex::Regex;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// Segundos Unix agora (UTC).
pub fn agora() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn fuso_local() -> &'static TimeZone {
    static FUSO: OnceLock<TimeZone> = OnceLock::new();
    FUSO.get_or_init(TimeZone::system)
}

/// `dt.astimezone().strftime("%d/%m %H:%M")`, ou "?" sem data.
pub fn hora_local(segundos: Option<i64>) -> String {
    segundos
        .and_then(|s| Timestamp::from_second(s).ok())
        .map(|t| {
            t.to_zoned_datetime(fuso_local().clone())
                .strftime("%d/%m %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "?".into())
}

/// Dia do calendário local, `AAAA-MM-DD`; vazio se o instante não couber no calendário.
pub fn dia_local(segundos: i64) -> String {
    Timestamp::from_second(segundos)
        .map(|t| {
            t.to_zoned_datetime(fuso_local().clone())
                .strftime("%Y-%m-%d")
                .to_string()
        })
        .unwrap_or_default()
}

fn regex_reset() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)resets?\s+(?:at\s+)?(?:(mon|tue|wed|thu|fri|sat|sun)\w*\s+)?(\d{1,2})(?::(\d{2}))?\s*(am|pm)(?:\s*\(([^)]+)\))?",
        )
        .ok()
    })
    .as_ref()
}

const DIAS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

/// Interpreta "resets 3:45pm", "resets Mon 12:00am", "resets 2:50am (America/Sao_Paulo)".
///
/// O relógio de parede no fuso do texto (ou no local, com o
/// deslocamento fixo do instante de referência), avançando dia a dia (ou semana a semana,
/// com dia da semana) até passar da referência.
pub fn reset_do_texto(texto: &str, referencia: i64) -> Option<i64> {
    let m = regex_reset()?.captures(texto)?;
    let hora: i64 = m.get(2)?.as_str().parse().ok()?;
    let ampm = m.get(4)?.as_str().to_lowercase();
    let hora = hora % 12 + if ampm == "pm" { 12 } else { 0 };
    let minuto: i64 = match m.get(3) {
        Some(x) => x.as_str().parse().ok()?,
        None => 0,
    };
    let dia = m.get(1).map(|d| d.as_str().to_lowercase());
    let referencia = Timestamp::from_second(referencia).ok()?;
    // Fuso nomeado (zoneinfo) ou, sem ele, o local com o deslocamento fixo da referência
    // (deslocamento fixo do instante).
    let nomeado = m.get(5).and_then(|n| TimeZone::get(n.as_str().trim()).ok());
    let fuso = match nomeado {
        Some(f) => f,
        None => TimeZone::fixed(fuso_local().to_offset(referencia)),
    };
    let base: DateTime = fuso.to_datetime(referencia);
    // Hora ou minuto inválido: sem reset.
    let mut alvo = base
        .with()
        .hour(i8::try_from(hora).ok()?)
        .minute(i8::try_from(minuto).ok()?)
        .second(0)
        .subsec_nanosecond(0)
        .build()
        .ok()?;
    if let Some(d) = &dia {
        let pos = DIAS.iter().position(|x| d.starts_with(x))? as i64;
        let atual = i64::from(alvo.weekday().to_monday_zero_offset());
        alvo = alvo
            .checked_add(Span::new().days((pos - atual).rem_euclid(7)))
            .ok()?;
    }
    let passo = if dia.is_some() { 7 } else { 1 };
    while alvo <= base {
        alvo = alvo.checked_add(Span::new().days(passo)).ok()?;
    }
    fuso.to_timestamp(alvo).ok().map(Timestamp::as_second)
}

#[cfg(test)]
mod testes {
    use super::*;
    use roteador_nucleo::tempo::{escrever_iso, ler_iso};

    #[test]
    fn reset_com_fuso_nomeado() {
        // 2026-12-24 12:00 UTC = 09:00 em São Paulo (-03).
        let referencia = ler_iso("2026-12-24T12:00:00+00:00").unwrap_or(0);
        let r = reset_do_texto(
            "limit reached, resets 2:50pm (America/Sao_Paulo)",
            referencia,
        );
        assert_eq!(
            r.map(escrever_iso).as_deref(),
            Some("2026-12-24T17:50:00+00:00")
        );
        let r = reset_do_texto("resets 8am (America/Sao_Paulo)", referencia);
        assert_eq!(
            r.map(escrever_iso).as_deref(),
            Some("2026-12-25T11:00:00+00:00")
        );
        // 24/12/2026 é quinta: "Mon" vai para 28/12.
        let r = reset_do_texto("resets Mon 12:00am (America/Sao_Paulo)", referencia);
        assert_eq!(
            r.map(escrever_iso).as_deref(),
            Some("2026-12-28T03:00:00+00:00")
        );
        assert_eq!(reset_do_texto("sem horário", referencia), None);
    }
}
