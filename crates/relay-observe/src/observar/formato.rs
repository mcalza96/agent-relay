//! Formato compatible con Python para `observar` (RUST-84C).
//!
//! La tabla y el snapshot deben reproducir byte por byte lo que imprimía
//! `scripts/observe/observe.py`: enteros sin decimal, flotantes integrales
//! con `.0`, medianas que conservan el tipo en conteos impares y p90 por
//! rango más cercano. Todo lo que ya existe en `pulso` se reutiliza.

use serde_json::Value;

/// Entero JSON (los booleanos no son conteos).
pub(crate) fn entero(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64(),
        _ => None,
    }
}

/// Número JSON como f64 (los booleanos no son medidas).
pub(crate) fn flotante(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// `str(float)` de Python: integral con `.0`, resto en forma corta.
pub(crate) fn py_num(x: f64) -> String {
    if x.fract() == 0.0 && x.is_finite() && x.abs() < 1e16 {
        format!("{x:.1}")
    } else {
        format!("{x}")
    }
}

/// `str(round(x, 1))` de Python (mitades al par).
pub(crate) fn py_redondea1(x: f64) -> String {
    py_num((x * 10.0).round_ties_even() / 10.0)
}

/// `round(100 * parte / total)` de Python como entero (mitades al par).
pub(crate) fn py_porciento(parte: f64, total: f64) -> i64 {
    if total == 0.0 {
        return 0;
    }
    (100.0 * parte / total).round_ties_even() as i64
}

/// Mediana que conserva el tipo en conteos impares (`statistics.median`).
pub(crate) fn mediana(vals: &[Value]) -> Value {
    let refs: Vec<&Value> = vals.iter().collect();
    crate::pulso::mediana_val(&refs)
}

/// p90 por rango más cercano (`firmas._p90`).
pub(crate) fn p90(vals: &[Value]) -> Value {
    let refs: Vec<&Value> = vals.iter().collect();
    crate::pulso::p90_val(&refs)
}

/// `(mediana, p90)` o `(None, None)` sin valores.
pub(crate) fn stat(vals: &[Value]) -> (Value, Value) {
    if vals.is_empty() {
        (Value::Null, Value::Null)
    } else {
        (mediana(vals), p90(vals))
    }
}

/// Entero si es integral (la mediana de n par puede dar .5).
pub(crate) fn dev_num_val(v: Value) -> Value {
    match v {
        Value::Number(n) => n
            .as_f64()
            .map(crate::pulso::entero_o_decimal)
            .unwrap_or(Value::Number(n)),
        otro => otro,
    }
}

/// Verdad de Python sobre un valor JSON (`or`, `if`, `any`).
pub(crate) fn py_verdadero(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

/// Celda de la tabla de devs: `s/d` sin valor, integral sin decimal.
pub(crate) fn celda(v: &Value) -> String {
    match v {
        Value::Null => "s/d".to_string(),
        Value::Number(n) => format!("{n}"),
        Value::String(s) => s.clone(),
        Value::Bool(b) => format!("{b}"),
        _ => v.to_string(),
    }
}

/// `AAAA-MM-DD` del sello o `sin-fecha` (nunca inventa fecha).
///
/// Python lo saca de `fromisoformat` con respaldo en una búsqueda de la
/// expresión `(\d{4}-\d{2}-\d{2})`: el primer encaje manda sin validar.
pub(crate) fn dia_de(sello: Option<&str>) -> String {
    let s = sello.unwrap_or("");
    let b = s.as_bytes();
    let mut i = 0;
    while i + 10 <= b.len() {
        if b[i + 4] == b'-'
            && b[i + 7] == b'-'
            && b[i..i + 4].iter().all(u8::is_ascii_digit)
            && b[i + 5..i + 7].iter().all(u8::is_ascii_digit)
            && b[i + 8..i + 10].iter().all(u8::is_ascii_digit)
        {
            return s[i..i + 10].to_string();
        }
        i += 1;
    }
    "sin-fecha".to_string()
}

fn dias_desde_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_desde_dias(z: i64) -> (i64, u32, u32) {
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

fn dos(s: &str) -> Option<i64> {
    if s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse().ok()
    } else {
        None
    }
}

fn cuatro(s: &str) -> Option<i64> {
    if s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse().ok()
    } else {
        None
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

fn epoch_fecha(y: i64, mes: i64, d: i64, hh: i64, mm: i64, ss: f64, off_min: i32) -> Option<f64> {
    if !(1..=12).contains(&mes) || !(1..=31).contains(&d) || !(0..24).contains(&hh) {
        return None;
    }
    if !(0..60).contains(&mm) || !(0..61).contains(&(ss as i64)) || !ss.is_finite() {
        return None;
    }
    Some(
        dias_desde_civil(y, mes, d) as f64 * 86400.0 + hh as f64 * 3600.0 + mm as f64 * 60.0 + ss
            - off_min as f64 * 60.0,
    )
}

/// Parte `AAAA-MM-DD[T ]HH:MM[:SS[.frac]][offset]`; `None` si no parsea.
fn epoch_iso(s: &str) -> Option<f64> {
    let t = s.trim().replace('Z', "+00:00");
    let i = t.find(['T', ' '])?;
    let (fecha, hora) = (t[..i].to_string(), t[i + 1..].to_string());
    let f: Vec<&str> = fecha.split('-').collect();
    if f.len() != 3 {
        return None;
    }
    let (y, mes, d) = (cuatro(f[0])?, dos(f[1])?, dos(f[2])?);
    let hora_limpia = hora
        .split(['+', '-'])
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    let h: Vec<&str> = hora_limpia.split(':').collect();
    if h.len() < 2 {
        return None;
    }
    let (hh, mm) = (dos(h[0])?, dos(h[1])?);
    let ss: f64 = if h.len() > 2 { h[2].parse().ok()? } else { 0.0 };
    epoch_fecha(y, mes, d, hh, mm, ss, offset_minutos(&t))
}

/// `registros._epoch_texto`: fecha suelta no es sello; número directo;
/// ISO con `Z`; últimas tres palabras (`AAAA-MM-DD HH:MM ±HHMM`).
pub(crate) fn epoch_valor(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(_) | Value::Null | Value::Array(_) | Value::Object(_) => None,
        Value::Number(n) => n.as_f64().filter(|x| *x > 0.0),
        Value::String(s) => epoch_texto(s),
    }
}

fn epoch_texto(texto: &str) -> Option<f64> {
    let t = texto.trim();
    if t.len() == 10
        && t.as_bytes()[4] == b'-'
        && t.as_bytes()[7] == b'-'
        && t.replace('-', "").bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    if let Ok(x) = t.parse::<f64>() {
        return Some(x);
    }
    if let Some(dt) = epoch_iso(t) {
        return Some(dt);
    }
    let partes: Vec<&str> = t.split_whitespace().collect();
    if partes.len() >= 3 {
        return epoch_iso(&partes[..3].join(" "));
    }
    None
}

/// `datetime.fromtimestamp(epoca, tz).isoformat(timespec="seconds")`.
pub(crate) fn iso_con_offset(epoca: f64, off_min: i32) -> String {
    let total = (epoca as i64) + off_min as i64 * 60;
    let dias = total.div_euclid(86400);
    let resto = total.rem_euclid(86400);
    let (y, mes, d) = civil_desde_dias(dias);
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
    use serde_json::json;

    #[test]
    fn dia_o_sin_fecha() {
        assert_eq!(dia_de(Some("2026-11-24T10:00:00-03:00")), "2026-11-24");
        assert_eq!(dia_de(Some("2026-11-24 10:00 -0300")), "2026-11-24");
        assert_eq!(dia_de(Some("2026-13-45")), "2026-13-45");
        assert_eq!(dia_de(None), "sin-fecha");
        assert_eq!(dia_de(Some("basura")), "sin-fecha");
    }

    #[test]
    fn epoch_tres_zonas() {
        assert_eq!(epoch_valor(&json!("2026-11-24")), None);
        assert_eq!(epoch_valor(&json!(true)), None);
        assert_eq!(epoch_valor(&json!(0)), None);
        assert_eq!(epoch_valor(&json!(1700000000.0)), Some(1700000000.0));
        let iso = epoch_valor(&json!("2026-11-24T10:00:00-03:00")).expect("iso");
        let z = epoch_valor(&json!("2026-11-24T13:00:00Z")).expect("z");
        assert!((iso - z).abs() < 1.0, "{iso} vs {z}");
        let wakes = epoch_valor(&json!("2026-11-24 10:00 -0300")).expect("wakes");
        assert!((wakes - z).abs() < 1.0, "{wakes} vs {z}");
        assert_eq!(epoch_valor(&json!("no es fecha ni numero")), None);
    }

    #[test]
    fn iso_ida_y_vuelta() {
        assert_eq!(
            iso_con_offset(1700000000.0, -180),
            "2023-11-14T19:13:20-03:00"
        );
    }

    #[test]
    fn numeros_como_python() {
        assert_eq!(py_num(50.0), "50.0");
        assert_eq!(py_num(12.5), "12.5");
        assert_eq!(py_redondea1(399.66666666666663), "399.7");
        assert_eq!(py_redondea1(200.0), "200.0");
        assert_eq!(py_porciento(400.0, 1400.0), 29);
    }
}
