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

/// Local civil stamp (`YYYY-MM-DDTHH:MM:SS±HH:MM`) of an epoch instant
/// under a given UTC offset in seconds: the exact shape `date +%z`
/// produced (`+HHMM`, with the colon inserted). Pure: the caller supplies
/// the offset in force at that instant, so the same instant before and
/// after an offset change stamps with each side's own offset.
#[must_use]
pub fn instante_local_de(ahora: i64, desfase: i64) -> String {
    let local = ahora + desfase;
    let (anyo, mes, dia) = civil_desde_dias(local.div_euclid(86_400));
    let resto = local.rem_euclid(86_400);
    let signo = if desfase < 0 { "-" } else { "+" };
    let magnitud = desfase.unsigned_abs();
    format!(
        "{anyo:04}-{mes:02}-{dia:02}T{:02}:{:02}:{:02}{signo}{:02}:{:02}",
        resto / 3_600,
        resto % 3_600 / 60,
        resto % 60,
        magnitud / 3_600,
        magnitud % 3_600 / 60,
    )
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
    fn local_stamp_applies_each_side_of_a_dst_change_to_a_fixed_date() {
        // America/New_York rules, supplied as the offsets the zone is in
        // force on each side: standard time in winter, daylight in summer.
        let winter = parsear_iso("2026-01-15T12:00:00Z").unwrap() as i64;
        let summer = parsear_iso("2026-07-15T12:00:00Z").unwrap() as i64;
        assert_eq!(
            instante_local_de(winter, -5 * 3_600),
            "2026-01-15T07:00:00-05:00"
        );
        assert_eq!(
            instante_local_de(summer, -4 * 3_600),
            "2026-07-15T08:00:00-04:00"
        );
        // Spring forward (2026-03-08): 01:59:59 standard is followed by
        // 03:00:00 daylight; the 02:00 hour never stamps.
        let before_spring = parsear_iso("2026-03-08T06:59:59Z").unwrap() as i64;
        let after_spring = parsear_iso("2026-03-08T07:00:00Z").unwrap() as i64;
        assert_eq!(
            instante_local_de(before_spring, -5 * 3_600),
            "2026-03-08T01:59:59-05:00"
        );
        assert_eq!(
            instante_local_de(after_spring, -4 * 3_600),
            "2026-03-08T03:00:00-04:00"
        );
        // Fall back (2026-11-01): the 01:00 hour stamps twice, told apart
        // only by the offset.
        let before_fall = parsear_iso("2026-11-01T05:59:59Z").unwrap() as i64;
        let after_fall = parsear_iso("2026-11-01T06:00:00Z").unwrap() as i64;
        assert_eq!(
            instante_local_de(before_fall, -4 * 3_600),
            "2026-11-01T01:59:59-04:00"
        );
        assert_eq!(
            instante_local_de(after_fall, -5 * 3_600),
            "2026-11-01T01:00:00-05:00"
        );
    }

    #[test]
    fn local_stamp_keeps_the_offset_shape_without_dst_and_at_zero() {
        // A fixed-offset zone stamps the same offset in January and July.
        let winter = parsear_iso("2026-01-15T12:00:00Z").unwrap() as i64;
        let summer = parsear_iso("2026-07-15T12:00:00Z").unwrap() as i64;
        assert_eq!(
            instante_local_de(winter, 5 * 3_600 + 1_800),
            "2026-01-15T17:30:00+05:30"
        );
        assert_eq!(
            instante_local_de(summer, 5 * 3_600 + 1_800),
            "2026-07-15T17:30:00+05:30"
        );
        // Zero offset stamps `+00:00`, never `Z`; a negative offset rolls
        // the civil date back across midnight.
        assert_eq!(instante_local_de(winter, 0), "2026-01-15T12:00:00+00:00");
        let early = parsear_iso("2026-01-15T01:00:00Z").unwrap() as i64;
        assert_eq!(
            instante_local_de(early, -5 * 3_600),
            "2026-01-14T20:00:00-05:00"
        );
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
