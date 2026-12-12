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
    let zona = zona.strip_suffix(":00").unwrap_or(zona);
    let (zh, zm): (i64, i64) = if zona == "+00" || zona == "+00:00" {
        (0, 0)
    } else {
        let z = zona.strip_prefix(['+', '-'])?;
        let mut z = z.split(':');
        (z.next()?.parse().ok()?, z.next()?.parse().ok()?)
    };
    let signo = if zona.starts_with('-') { -1.0 } else { 1.0 };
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

/// Current local time with numeric offset (`YYYY-MM-DDTHH:MM:SS±HH:MM`),
/// for stamp lines.
#[must_use]
pub fn ahora_iso() -> String {
    // `date` prints `+HHMM`; stamps use `+HH:MM`.
    std::process::Command::new("date")
        .arg("+%Y-%m-%dT%H:%M:%S%z")
        .output()
        .ok()
        .map(|o| {
            let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if t.len() > 5 {
                let (a, b) = t.split_at(t.len() - 2);
                format!("{a}:{b}")
            } else {
                t
            }
        })
        .unwrap_or_default()
}
