//! Datas ISO 8601 sem dependência: o núcleo recebe o "agora" pronto (segundos Unix UTC).
//!
//! Formato gravado igual ao do Python (`datetime.isoformat(timespec="seconds")` em
//! UTC): `AAAA-MM-DDTHH:MM:SS+00:00`.

/// Dias desde 1970-01-01 para a data civil (algoritmo de Howard Hinnant).
fn dias_de_civil(ano: i64, mes: i64, dia: i64) -> i64 {
    let a = if mes <= 2 { ano - 1 } else { ano };
    let era = a.div_euclid(400);
    let ano_da_era = a - era * 400;
    let m = if mes > 2 { mes - 3 } else { mes + 9 };
    let dia_do_ano = (153 * m + 2) / 5 + dia - 1;
    let dia_da_era = ano_da_era * 365 + ano_da_era / 4 - ano_da_era / 100 + dia_do_ano;
    era * 146_097 + dia_da_era - 719_468
}

/// Data civil para os dias desde 1970-01-01.
fn civil_de_dias(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let dia_da_era = z - era * 146_097;
    let ano_da_era =
        (dia_da_era - dia_da_era / 1460 + dia_da_era / 36_524 - dia_da_era / 146_096) / 365;
    let dia_do_ano = dia_da_era - (365 * ano_da_era + ano_da_era / 4 - ano_da_era / 100);
    let mp = (5 * dia_do_ano + 2) / 153;
    let dia = dia_do_ano - (153 * mp + 2) / 5 + 1;
    let mes = if mp < 10 { mp + 3 } else { mp - 9 };
    let ano = ano_da_era + era * 400 + i64::from(mes <= 2);
    (ano, mes, dia)
}

fn numero(texto: &str) -> Option<i64> {
    if texto.is_empty() || !texto.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    texto.parse().ok()
}

/// Lê `AAAA-MM-DDTHH:MM:SS[.fração][Z|±HH:MM]` (sem fuso = UTC, como o `de_iso` do Python).
pub fn ler_iso(texto: &str) -> Option<i64> {
    let texto = texto.trim();
    let (data, resto) = texto.split_at_checked(10)?;
    let mut partes = data.split('-');
    let (ano, mes, dia) = (
        numero(partes.next()?)?,
        numero(partes.next()?)?,
        numero(partes.next()?)?,
    );
    if partes.next().is_some() || !(1..=12).contains(&mes) || !(1..=31).contains(&dia) {
        return None;
    }
    let mut segundos = 0;
    let mut deslocamento = 0;
    if !resto.is_empty() {
        let resto = resto
            .strip_prefix('T')
            .or_else(|| resto.strip_prefix(' '))?;
        let (hora, fuso) = match resto.find(['Z', '+', '-']) {
            Some(i) => resto.split_at(i),
            None => (resto, ""),
        };
        let hora = hora.split('.').next()?;
        let mut hms = hora.split(':');
        let h = numero(hms.next()?)?;
        let m = hms.next().map(numero).unwrap_or(Some(0))?;
        let s = hms.next().map(numero).unwrap_or(Some(0))?;
        segundos = h * 3600 + m * 60 + s;
        if let Some(sinal) = fuso.chars().next().filter(|c| *c == '+' || *c == '-') {
            let mut hm = fuso[1..].split(':');
            let fh = numero(hm.next()?)?;
            let fm = hm.next().map(numero).unwrap_or(Some(0))?;
            deslocamento = (fh * 3600 + fm * 60) * if sinal == '-' { -1 } else { 1 };
        }
    }
    Some(dias_de_civil(ano, mes, dia) * 86_400 + segundos - deslocamento)
}

/// Grava em UTC no formato do Python.
pub fn escrever_iso(segundos: i64) -> String {
    let (ano, mes, dia) = civil_de_dias(segundos.div_euclid(86_400));
    let s = segundos.rem_euclid(86_400);
    format!(
        "{ano:04}-{mes:02}-{dia:02}T{:02}:{:02}:{:02}+00:00",
        s / 3600,
        (s % 3600) / 60,
        s % 60
    )
}

/// `AAAAMMDD` em UTC (chave do contador diário de tarefas).
pub fn dia_compacto(segundos: i64) -> String {
    let (ano, mes, dia) = civil_de_dias(segundos.div_euclid(86_400));
    format!("{ano:04}{mes:02}{dia:02}")
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn ida_e_volta() {
        let t = ler_iso("2026-12-24T18:30:05+00:00");
        assert_eq!(
            t.map(escrever_iso).as_deref(),
            Some("2026-12-24T18:30:05+00:00")
        );
        assert_eq!(ler_iso("2026-12-24T15:30:05-03:00"), t);
        assert_eq!(ler_iso("2026-12-24T18:30:05.123Z"), t);
        assert_eq!(ler_iso("2026-12-24T18:30:05"), t);
        assert_eq!(t.map(dia_compacto).as_deref(), Some("20261224"));
        assert_eq!(ler_iso("lixo"), None);
        assert_eq!(escrever_iso(0), "1970-01-01T00:00:00+00:00");
    }
}
