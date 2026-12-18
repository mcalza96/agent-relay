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
    use serde_json::json;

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
