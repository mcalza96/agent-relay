//! Dates with a fixed offset, no clock and no external crate.
//!
//! Mirrors `fecha()` of the Python module: ISO 8601 (`T` or space, `Z` or
//! `±HH:MM`/`±HHMM`), `YYYY-MM-DD HH:MM[:SS] ±HHMM`, bare dates, and epoch
//! numbers. A value without offset is UTC, like Python's fallback. Fractions
//! of a second are dropped (intentional: the report prints whole seconds).

use serde_json::Value;

/// An instant plus the offset it was written with (the calendar date of a
/// merge is the date in its own offset, like `datetime.date()`).
#[derive(Debug, Clone, Copy)]
pub struct Ts {
    /// Seconds since the Unix epoch (UTC).
    pub utc: i64,
    /// Offset east of UTC, in seconds.
    pub off: i32,
}

fn dias_desde_civil(a: i64, m: i64, d: i64) -> i64 {
    let a = if m <= 2 { a - 1 } else { a };
    let era = a.div_euclid(400);
    let yoe = a - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_desde_dias(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn digitos(s: &str, n: usize) -> Option<i64> {
    if s.len() == n && s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse().ok()
    } else {
        None
    }
}

fn zona(t: &str) -> Option<i32> {
    let t = t.trim();
    if t.is_empty() || t == "Z" {
        return Some(0);
    }
    let signo = match t.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let r = &t[1..];
    let (h, m) = match r.len() {
        4 => (digitos(&r[..2], 2)?, digitos(&r[2..], 2)?),
        5 if r.as_bytes()[2] == b':' => (digitos(&r[..2], 2)?, digitos(&r[3..], 2)?),
        _ => return None,
    };
    Some(signo * (h * 3_600 + m * 60) as i32)
}

// Equality and order are by instant, like `datetime` (the offset only
// decides which calendar date it prints).
impl PartialEq for Ts {
    fn eq(&self, o: &Ts) -> bool {
        self.utc == o.utc
    }
}
impl Eq for Ts {}
impl PartialOrd for Ts {
    fn partial_cmp(&self, o: &Ts) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Ts {
    fn cmp(&self, o: &Ts) -> std::cmp::Ordering {
        self.utc.cmp(&o.utc)
    }
}
impl std::hash::Hash for Ts {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.utc.hash(h);
    }
}

impl Ts {
    /// Parses the text formats the sources use; `None` when none fits.
    pub fn parse(texto: &str) -> Option<Ts> {
        let t = texto.trim();
        if t.len() < 10 || !t.is_char_boundary(10) {
            return None;
        }
        let (fecha, resto) = t.split_at(10);
        let f: Vec<&str> = fecha.split('-').collect();
        if f.len() != 3 {
            return None;
        }
        let (a, m, d) = (digitos(f[0], 4)?, digitos(f[1], 2)?, digitos(f[2], 2)?);
        if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
            return None;
        }
        let (mut seg, mut off) = (0i64, 0i32);
        if !resto.is_empty() {
            let c = resto.chars().next()?;
            if c != 'T' && c != ' ' {
                return None;
            }
            let cuerpo = resto[1..].trim_start();
            let fin = cuerpo.find(['Z', '+', '-', ' ']).unwrap_or(cuerpo.len());
            let (hora, tz) = cuerpo.split_at(fin);
            let h: Vec<&str> = hora.split(':').collect();
            if h.len() < 2 || h.len() > 3 {
                return None;
            }
            let hh = digitos(h[0], 2)?;
            let mm = digitos(h[1], 2)?;
            let ss = match h.get(2) {
                Some(s) => digitos(s.split('.').next()?, 2)?,
                None => 0,
            };
            if hh > 23 || mm > 59 || ss > 59 {
                return None;
            }
            seg = hh * 3_600 + mm * 60 + ss;
            off = zona(tz)?;
        }
        let local = dias_desde_civil(a, m, d) * 86_400 + seg;
        Some(Ts {
            utc: local - i64::from(off),
            off,
        })
    }

    /// From a JSON value: text, or an epoch number (UTC).
    pub fn de_valor(v: &Value) -> Option<Ts> {
        match v {
            Value::String(s) => Ts::parse(s),
            Value::Number(n) => n.as_f64().map(|f| Ts {
                utc: f.floor() as i64,
                off: 0,
            }),
            _ => None,
        }
    }

    /// Hours from `ini` to `fin`; `None` when negative (like `_horas`).
    pub fn horas(ini: Option<Ts>, fin: Option<Ts>) -> Option<f64> {
        let h = (fin?.utc - ini?.utc) as f64 / 3_600.0;
        (h >= 0.0).then_some(h)
    }

    /// `self + segundos`, same offset.
    pub fn mas(self, segundos: i64) -> Ts {
        Ts {
            utc: self.utc + segundos,
            off: self.off,
        }
    }

    fn local(self) -> i64 {
        self.utc + i64::from(self.off)
    }

    /// `YYYY-MM-DD` in the instant's own offset.
    pub fn fecha(self) -> String {
        let (a, m, d) = civil_desde_dias(self.local().div_euclid(86_400));
        format!("{a:04}-{m:02}-{d:02}")
    }

    /// Days since epoch of the local calendar date.
    pub fn dia(self) -> i64 {
        self.local().div_euclid(86_400)
    }

    /// Python `datetime.isoformat()` for a whole-second aware datetime.
    pub fn iso(self) -> String {
        let r = self.local().rem_euclid(86_400);
        let o = self.off.abs();
        format!(
            "{}T{:02}:{:02}:{:02}{}{:02}:{:02}",
            self.fecha(),
            r / 3_600,
            r % 3_600 / 60,
            r % 60,
            if self.off < 0 { '-' } else { '+' },
            o / 3_600,
            o % 3_600 / 60
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatos_de_las_fuentes() {
        let a = Ts::parse("2026-11-30T12:00:00-03:00").unwrap();
        assert_eq!(a.iso(), "2026-11-30T12:00:00-03:00");
        assert_eq!(Ts::parse("2026-11-30 12:00 -0300"), Some(a));
        assert_eq!(
            Ts::parse("2026-11-30 15:00:00"),
            Ts::parse("2026-11-30T15:00:00Z")
        );
        assert_eq!(
            Ts::parse("2026-11-30").unwrap().iso(),
            "2026-11-30T00:00:00+00:00"
        );
        assert_eq!(Ts::parse("ayer"), None);
        assert_eq!(a.mas(-90 * 86_400).fecha(), "2026-09-01");
    }
}
