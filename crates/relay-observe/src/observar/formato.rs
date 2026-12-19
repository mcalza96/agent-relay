//! Formato compatible con Python para `observar` (RUST-84C).
//!
//! Enteros sin decimal y sellos ISO con el mismo desplazamiento que
//! imprimía `scripts/observe/observe.py`. Todo lo que ya existe en `pulso`
//! se reutiliza.

use serde_json::Value;

/// Entero JSON (los booleanos no son conteos).
pub(crate) fn entero(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64(),
        _ => None,
    }
}

/// Desplaza `±HH:MM`, `±HHMM`, `±HH` o `Z` a minutos (naive = UTC).
pub(crate) fn offset_minutos(s: &str) -> i32 {
    let t = s.trim();
    if t.ends_with('Z') {
        return 0;
    }
    let b = t.as_bytes();
    let mut i = b.len();
    while i > 0 && (b[i - 1].is_ascii_digit() || b[i - 1] == b':') {
        i -= 1;
    }
    if i == 0 || (b[i - 1] != b'+' && b[i - 1] != b'-') {
        return 0;
    }
    let signo = if b[i - 1] == b'-' { -1 } else { 1 };
    let resto: String = b[i..]
        .iter()
        .filter(|c| **c != b':')
        .map(|c| *c as char)
        .collect();
    let (hh, mm) = match resto.len() {
        2 => (resto.parse::<i32>().unwrap_or(0), 0),
        4 => (
            resto[..2].parse::<i32>().unwrap_or(0),
            resto[2..].parse::<i32>().unwrap_or(0),
        ),
        _ => return 0,
    };
    signo * (hh * 60 + mm)
}

/// `datetime.fromtimestamp(epoca, tz).isoformat(timespec="seconds")`.
pub(crate) fn iso_con_offset(epoca: f64, off_min: i32) -> String {
    let total = (epoca as i64) + off_min as i64 * 60;
    let dias = total.div_euclid(86400);
    let resto = total.rem_euclid(86400);
    let (y, mes, d) = relay_core::tiempo::civil_desde_dias(dias);
    let (hh, mm, ss) = (resto / 3600, (resto % 3600) / 60, resto % 60);
    let signo = if off_min < 0 { '-' } else { '+' };
    let off = off_min.abs();
    format!(
        "{y:04}-{mes:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}{signo}{:02}:{:02}",
        off / 60,
        off % 60
    )
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn iso_ida_y_vuelta() {
        assert_eq!(
            iso_con_offset(1700000000.0, -180),
            "2023-11-14T19:13:20-03:00"
        );
    }
}
