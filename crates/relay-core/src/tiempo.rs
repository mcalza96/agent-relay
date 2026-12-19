//! Single time primitives shared by the wake/sleep family: stamp parsing,
//! civil dates and local stamps. One definition each; callers import from
//! here instead of copying. (`ahora`, `dias_desde_civil` and `casa` live in
//! `entorno` and are not redefined here.)

#![forbid(unsafe_code)]

/// Parses `YYYY-MM-DDTHH:MM:SS[.f][±HH:MM|Z]` to epoch seconds.
#[must_use]
pub fn parsear_iso(texto: &str) -> Option<f64> {
    let (fecha_hora, zona) = if let Some(base) = texto.strip_suffix('Z') {
        (base, "+00:00")
    } else if let Some(i) = texto.rfind(['+', '-']) {
        if i < 10 {
            return None;
        }
        (&texto[..i], &texto[i..])
    } else {
        (texto, "+00:00")
    };
    let (fecha, hora) = fecha_hora.split_once('T')?;
    let mut f = fecha.split('-');
    let (anyo, mes, dia): (i64, i64, i64) = (
        f.next()?.parse().ok()?,
        f.next()?.parse().ok()?,
        f.next()?.parse().ok()?,
    );
    if f.next().is_some() || !(1..=12).contains(&mes) || !(1..=31).contains(&dia) {
        return None;
    }
    let mut h = hora.split(':');
    let hh: i64 = h.next()?.parse().ok()?;
    let mm: i64 = h.next()?.parse().ok()?;
    let ss: f64 = h.next()?.parse().ok()?;
    if h.next().is_some() || hh > 23 || mm > 59 || ss >= 61.0 {
        return None;
    }
    let signo = match zona.as_bytes().first() {
        Some(b'+') => 1.0,
        Some(b'-') => -1.0,
        _ => return None,
    };
    let resto = &zona[1..];
    let (zh, zm): (i64, i64) = if let Some((h, m)) = resto.split_once(':') {
        (h.parse().ok()?, m.parse().ok()?)
    } else if resto.len() == 4 {
        (resto[..2].parse().ok()?, resto[2..].parse().ok()?)
    } else if resto.len() == 2 {
        (resto.parse().ok()?, 0)
    } else {
        return None;
    };
    if zh > 23 || zm > 59 {
        return None;
    }
    let dias = crate::entorno::dias_desde_civil(anyo, mes, dia);
    Some(
        dias as f64 * 86_400.0 + (hh * 3_600 + mm * 60) as f64 + ss
            - signo * (zh * 3_600 + zm * 60) as f64,
    )
}

/// Resume time truncated to seconds with its offset; shapeless input passes
/// through unchanged.
#[must_use]
pub fn iso_segundos(reanudar: &str) -> String {
    let t = match reanudar.find('T') {
        Some(i) => i,
        None => return reanudar.to_string(),
    };
    let (fecha, resto) = reanudar.split_at(t);
    let cuerpo = &resto[1..];
    let zona = match cuerpo.rfind(['+', '-']) {
        Some(i) if i >= 8 => Some(i),
        _ => cuerpo.rfind('Z'),
    };
    let Some(z) = zona else {
        return reanudar.to_string();
    };
    let (hora, zona) = cuerpo.split_at(z);
    let hora = hora.split('.').next().unwrap_or(hora);
    format!("{fecha}T{hora}{zona}")
}

/// Epoch seconds for `YYYY-MM-DD HH:MM ±HHMM`; `None` on bad shape.
#[must_use]
pub fn parsear_estampa(texto: &str) -> Option<f64> {
    let (fecha_hora, zona) = texto.rsplit_once(' ')?;
    let (fecha, hora) = fecha_hora.split_once(' ')?;
    let mut f = fecha.split('-');
    let (anyo, mes, dia): (i64, i64, i64) = (
        f.next()?.parse().ok()?,
        f.next()?.parse().ok()?,
        f.next()?.parse().ok()?,
    );
    if f.next().is_some() {
        return None;
    }
    let mut h = hora.split(':');
    let (hh, mm): (i64, i64) = (h.next()?.parse().ok()?, h.next()?.parse().ok()?);
    if h.next().is_some()
        || hh > 23
        || mm > 59
        || !(1..=12).contains(&mes)
        || !(1..=31).contains(&dia)
    {
        return None;
    }
    let resto = zona.strip_prefix(['+', '-'])?;
    if zona.len() != 5 || resto.len() != 4 {
        return None;
    }
    let (zh, zm): (i64, i64) = (resto[..2].parse().ok()?, resto[2..].parse().ok()?);
    let signo = if zona.starts_with('-') { -1 } else { 1 };
    let dias = crate::entorno::dias_desde_civil(anyo, mes, dia);
    Some(
        dias as f64 * 86_400.0 + (hh * 3_600 + mm * 60) as f64
            - signo as f64 * (zh * 3_600 + zm * 60) as f64,
    )
}

/// Civil date for days since the Unix epoch (Hinnant's algorithm, inverse
/// of `entorno::dias_desde_civil`).
#[must_use]
pub fn civil_desde_dias(dias: i64) -> (i64, u32, u32) {
    let z = dias + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Epoch seconds to `YYYY-MM-DDTHH:MM:SSZ`.
#[must_use]
pub fn instante_de(ahora: f64) -> String {
    let secs = ahora as i64;
    let (y, m, d) = civil_desde_dias(secs.div_euclid(86400));
    let resto = secs.rem_euclid(86400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        resto / 3600,
        resto % 3600 / 60,
        resto % 60
    )
}

/// Seconds of the last wake from `sysctl -n kern.waketime`; `None` unreadable.
#[must_use]
pub fn waketime_de(salida: &str) -> Option<String> {
    let (_, cola) = salida.split_once("sec")?;
    let (_, cola) = cola.split_once('=')?;
    let numero: String = cola
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if numero.is_empty() {
        None
    } else {
        Some(numero)
    }
}

/// Current instant as the machine's local civil stamp
/// (`YYYY-MM-DDTHH:MM:SS±HH:MM`), for display fields: queue bookkeeping,
/// log lines and local day windows. Stored event `ts` never use it: every
/// one goes through [`utc`], the single normalizer to UTC `Z`.
#[must_use]
pub fn ahora_iso() -> String {
    crate::entorno::stamp_local()
}

/// Canonical UTC stamp (`YYYY-MM-DDTHH:MM:SSZ`) for any accepted instant;
/// `None` when it does not parse. The single normalizer of stored `ts`:
/// writers emit it, readers apply it to old rows instead of editing the
/// store (legacy rows carry `+00:00` or the machine's local offset).
#[must_use]
pub fn utc(texto: &str) -> Option<String> {
    parsear_iso(texto).map(instante_de)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod pruebas {
    use super::*;

    #[test]
    fn every_offset_spelling_names_the_same_instant() {
        let z = parsear_iso("2026-12-08T03:00:00Z").unwrap();
        assert_eq!(parsear_iso("2026-12-08T00:00:00-03:00"), Some(z));
        assert_eq!(parsear_iso("2026-12-08T03:00:00+00:00"), Some(z));
        assert_eq!(parsear_iso("2026-12-08T03:00:00+0000"), Some(z));
    }

    #[test]
    fn utc_normalizes_every_offset_to_z() {
        assert_eq!(
            utc("2026-12-08T00:00:00-03:00").as_deref(),
            Some("2026-12-08T03:00:00Z")
        );
        assert_eq!(
            utc("2026-12-08T03:00:00+00:00").as_deref(),
            Some("2026-12-08T03:00:00Z")
        );
        assert_eq!(
            utc("2026-12-08T03:00:00Z").as_deref(),
            Some("2026-12-08T03:00:00Z")
        );
    }
}
