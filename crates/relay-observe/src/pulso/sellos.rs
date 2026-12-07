//! Stamps and merge parsing (RUST-81).
//!
//! Epoch conversion mirrors `records.epoch`: numbers, ISO with offset,
//! `Z` and naive (assumed UTC); a bare date is never a stamp.
#![forbid(unsafe_code)]

use serde_json::Value;

fn dias_desde_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn dias_mes(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) {
                29
            } else {
                28
            }
        }
    }
}

fn epoch_dia(y: i64, m: i64, d: i64, h: i64, min: i64, s: i64) -> Option<f64> {
    if !(1..=12).contains(&m) || d < 1 || d > dias_mes(y, m) {
        return None;
    }
    if !(0..24).contains(&h) || !(0..60).contains(&min) || !(0..61).contains(&s) {
        return None;
    }
    Some((dias_desde_civil(y, m, d) as f64) * 86400.0 + (h * 3600 + min * 60 + s) as f64)
}

fn dos_digitos(s: &str) -> Option<i64> {
    if s.len() == 2 && s.bytes().all(|c| c.is_ascii_digit()) {
        s.parse().ok()
    } else {
        None
    }
}

/// Epoch of a stamp in the three zones of the tree.
pub fn epocho(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(_) | Value::Null => None,
        Value::Number(n) => {
            let x = n.as_f64()?;
            if x > 0.0 {
                Some(x)
            } else {
                None
            }
        }
        Value::String(texto) => epoch_texto(texto.trim()),
        _ => None,
    }
}

fn epoch_texto(texto: &str) -> Option<f64> {
    if texto.is_empty() {
        return None;
    }
    if texto.len() == 10
        && texto.as_bytes()[4] == b'-'
        && texto.as_bytes()[7] == b'-'
        && texto[..4].bytes().all(|c| c.is_ascii_digit())
        && texto[5..7].bytes().all(|c| c.is_ascii_digit())
        && texto[8..].bytes().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    if let Ok(x) = texto.parse::<f64>() {
        return Some(x);
    }
    let (fecha, resto) = texto.split_once(['T', ' '])?;
    let mut f = fecha.split('-');
    let (y, m, d) = (
        f.next()?.parse().ok()?,
        f.next()?.parse().ok()?,
        f.next()?.parse().ok()?,
    );
    if f.next().is_some() {
        return None;
    }
    let (hora, zona) = if let Some(i) = resto.find(['+', '-']) {
        (&resto[..i], Some(&resto[i..]))
    } else if resto.strip_suffix(['Z', 'z']).is_some() {
        (&resto[..resto.len() - 1], Some("+00:00"))
    } else {
        (resto, None)
    };
    let mut h = hora.split(':');
    let (hh, mm): (i64, i64) = (h.next()?.parse().ok()?, h.next()?.parse().ok()?);
    let ss: i64 = match h.next() {
        None => 0,
        Some(s) => s.split('.').next()?.parse().ok()?,
    };
    if h.next().is_some() {
        return None;
    }
    let base = epoch_dia(y, m, d, hh, mm, ss)?;
    let off = match zona {
        None => 0.0,
        Some(z) => {
            let z = z.replace(':', "");
            let (sig, dig) = match z.strip_prefix('+') {
                Some(d) => (1.0, d),
                None => (-1.0, z.strip_prefix('-')?),
            };
            if dig.len() != 4 {
                return None;
            }
            let (zh, zm) = (dos_digitos(&dig[..2])?, dos_digitos(&dig[2..])?);
            sig * (zh * 3600 + zm * 60) as f64
        }
    };
    Some(base - off)
}

/// Local `HH:MM` of an epoch under a fixed UTC offset.
pub fn hora_hm(t: f64, tz_off: f64) -> String {
    let del_dia = ((t + tz_off) % 86400.0 + 86400.0) % 86400.0;
    format!(
        "{:02}:{:02}",
        (del_dia / 3600.0) as i64,
        ((del_dia % 3600.0) / 60.0) as i64
    )
}

/// PR number of a GitHub merge: `Merge pull request #N` or squash `(#N)`.
pub fn pr_de_merge(asunto: &str) -> Option<i64> {
    let bajo = asunto.to_lowercase();
    for marca in ["merge pull request #", "pull request #"] {
        if let Some(i) = bajo.find(marca) {
            let resto = &asunto[i + marca.len()..];
            let digitos: String = resto.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(n) = digitos.parse::<i64>() {
                return Some(n);
            }
        }
    }
    if let Some(i) = asunto.rfind("(#") {
        let resto = &asunto[i + 2..];
        let digitos: String = resto.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digitos.parse::<i64>() {
            return Some(n);
        }
    }
    None
}

/// `{pr: epoch}` of merges in `[desde, hasta]` from raw `git log` lines.
pub fn merges_de_lineas(lineas: &[&str], desde: f64, hasta: f64) -> Vec<(i64, f64)> {
    let mut pares: Vec<(i64, f64)> = Vec::new();
    for linea in lineas {
        let (sello, asunto) = match linea.split_once('\t') {
            Some(par) => par,
            None => continue,
        };
        let Ok(t) = sello.trim().parse::<f64>() else {
            continue;
        };
        if !(desde <= t && t <= hasta) {
            continue;
        }
        if let Some(pr) = pr_de_merge(asunto) {
            if !pares.iter().any(|(p, _)| *p == pr) {
                pares.push((pr, t));
            }
        }
    }
    pares
}
