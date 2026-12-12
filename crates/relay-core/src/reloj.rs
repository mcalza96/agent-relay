//! Sleep-aware clock (RUST-50): the routine that discounts machine rest.
//!
//! Pure port of `scripts/core/reposo.py`. The operating-system source is an
//! injectable [`FuenteReposo`]; with no source (or a failing one) the result
//! is the plain wall clock, exactly like Python. No `std::env` here: the
//! caller resolves the source and passes the pairs in.

/// Sleep source: `(start, end)` epoch pairs clipped by the caller window.
///
/// Implemented for closures, so tests pass a fixed vector and the daemon
/// passes the macOS reader. A failing source reports no sleep.
pub trait FuenteReposo {
    /// Sleep pairs of the pass, unfiltered; the core clips each window.
    fn intervalos(&self, desde: f64, hasta: f64) -> Vec<(f64, f64)>;
}

impl<F> FuenteReposo for F
where
    F: Fn(f64, f64) -> Vec<(f64, f64)>,
{
    fn intervalos(&self, desde: f64, hasta: f64) -> Vec<(f64, f64)> {
        (*self)(desde, hasta)
    }
}

/// No sleep: the wall clock, as if the machine never rested.
#[derive(Debug, Clone, Copy, Default)]
pub struct SinReposo;

impl FuenteReposo for SinReposo {
    fn intervalos(&self, _desde: f64, _hasta: f64) -> Vec<(f64, f64)> {
        Vec::new()
    }
}

impl FuenteReposo for Vec<(f64, f64)> {
    /// A fixed pair list ignores the window; the caller clips per window.
    fn intervalos(&self, _desde: f64, _hasta: f64) -> Vec<(f64, f64)> {
        self.clone()
    }
}

/// Sleep clipped to the window; `[]` with no data.
#[must_use]
pub fn recortar(pares: &[(f64, f64)], desde: f64, hasta: f64) -> Vec<(f64, f64)> {
    let mut recortados = Vec::new();
    for (ini, fin) in pares {
        if *fin > *ini && *fin > desde && *ini < hasta {
            recortados.push((ini.max(desde), fin.min(hasta)));
        }
    }
    recortados
}

/// Awake minutes between `desde` and `hasta`.
#[must_use]
pub fn minutos_despiertos(desde: f64, hasta: f64, fuente: &dyn FuenteReposo) -> f64 {
    let pares = fuente.intervalos(desde, hasta);
    let reposo: f64 = recortar(&pares, desde, hasta)
        .iter()
        .map(|(ini, fin)| fin - ini)
        .sum();
    ((hasta - desde - reposo) / 60.0).max(0.0)
}

/// End of the last rest of the window, or `None` without rest.
#[must_use]
pub fn despertar_entre(desde: f64, hasta: f64, fuente: &dyn FuenteReposo) -> Option<f64> {
    recortar(&fuente.intervalos(desde, hasta), desde, hasta)
        .iter()
        .map(|(_, fin)| *fin)
        .fold(None, |maximo: Option<f64>, fin| {
            Some(maximo.map_or(fin, |m| m.max(fin)))
        })
}

/// First pass after waking: silent, records the fact in `visto`.
///
/// The next pass already measures with [`minutos_despiertos`]. Returns
/// whether this pass woke up after a rest unseen before.
#[derive(Debug, Clone, Default)]
pub struct Vigilia {
    visto: Option<f64>,
}

impl Vigilia {
    /// Empty: no rest seen yet.
    #[must_use]
    pub fn nueva() -> Self {
        Self { visto: None }
    }

    /// Silence this pass when it follows an unseen wake; `false` otherwise.
    pub fn pasada_muda(&mut self, hoy: f64, fuente: &dyn FuenteReposo, ventana_s: f64) -> bool {
        let Some(despertar) = despertar_entre(hoy - ventana_s, hoy, fuente) else {
            return false;
        };
        let muda = self.visto != Some(despertar);
        self.visto = Some(despertar);
        muda
    }
}

/// Days from civil (Hinnant): inverse of the civil-from-days used to print.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Epoch seconds for an `Instante` (`YYYY-MM-DDTHH:MM:SSZ`) or a Python `FMT`
/// stamp (`YYYY-MM-DD HH:MM +ZZZZ`); `None` when it does not parse.
#[must_use]
pub fn epoch_of(text: &str) -> Option<i64> {
    let b = text.as_bytes();
    if b.len() < 16 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let sep = b.get(10)?;
    if !matches!(sep, b'T' | b' ') {
        return None;
    }
    let year = text.get(0..4)?.parse::<i64>().ok()?;
    let month = text.get(5..7)?.parse::<i64>().ok()?;
    let day = text.get(8..10)?.parse::<i64>().ok()?;
    let hour = text.get(11..13)?.parse::<i64>().ok()?;
    let min = text.get(14..16)?.parse::<i64>().ok()?;
    let mut sec = 0i64;
    let mut offset = 0i64;
    let rest = text.get(16..).unwrap_or("");
    if *sep == b'T' {
        // `HH:MM:SSZ` (what `Sistema` prints) or `HH:MM:SS±HH:MM`
        // (the launch log's local RFC 3339 stamp).
        let sec_text = rest.strip_prefix(':')?.get(0..2)?;
        sec = sec_text.parse::<i64>().ok()?;
        let zone = rest.get(3..)?;
        if zone != "Z" {
            let zb = zone.as_bytes();
            if zb.len() != 6 || !matches!(zb[0], b'+' | b'-') || zb[3] != b':' {
                return None;
            }
            let sign = if zb[0] == b'-' { -1 } else { 1 };
            let zh = zone.get(1..3)?.parse::<i64>().ok()?;
            let zm = zone.get(4..6)?.parse::<i64>().ok()?;
            offset = sign * (zh * 3600 + zm * 60);
        }
    } else {
        // Python `FMT`: `HH:MM +ZZZZ`.
        let zone = rest.strip_prefix(' ')?;
        if zone.len() == 5 && (zone.starts_with('+') || zone.starts_with('-')) {
            let sign = if zone.starts_with('-') { -1 } else { 1 };
            let zh = zone.get(1..3)?.parse::<i64>().ok()?;
            let zm = zone.get(3..5)?.parse::<i64>().ok()?;
            offset = sign * (zh * 3600 + zm * 60);
        } else if !zone.is_empty() {
            return None;
        }
    }
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if hour > 23 || min > 59 || sec > 60 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(days * 86400 + hour * 3600 + min * 60 + sec - offset)
}

/// Civil date from days since epoch (Hinnant), inverse of `days_from_civil`.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Python `FMT` stamp (`YYYY-MM-DD HH:MM +0000`) for a `Sent` cell.
#[must_use]
pub fn fmt_cuando(epoch: i64) -> String {
    let days = epoch.div_euclid(86400);
    let rest = epoch.rem_euclid(86400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} +0000",
        rest / 3600,
        rest % 3600 / 60,
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod pruebas {
    use super::*;

    #[test]
    fn epoch_roundtrip_fmt() {
        let text = "2026-12-01 12:00 +0000";
        let epoch = epoch_of(text).unwrap();
        assert_eq!(fmt_cuando(epoch), text);
    }

    #[test]
    fn epoch_rfc3339_utc() {
        assert_eq!(epoch_of("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            epoch_of("2026-12-01T12:00:00Z"),
            epoch_of("2026-12-01 12:00 +0000")
        );
    }

    #[test]
    fn epoch_rejects_garbage() {
        assert_eq!(
            epoch_of("2026-12-09T15:33:03-03:00"),
            epoch_of("2026-12-09T18:33:03Z")
        );
        assert_eq!(epoch_of("2026-12-09T15:33:03-0300"), None);
        assert_eq!(epoch_of("ayer"), None);
        assert_eq!(epoch_of("2026-13-01T00:00:00Z"), None);
        assert_eq!(epoch_of(""), None);
    }
}
