//! Pure panel formatting: numbers, durations, levels and role cells.
//!
//! Ports the `panel.py` helpers (`_n`, `_dur`, `_ms`, `_pct`, `_nombre`,
//! `_dato`, `_usd`) plus the small pure rules the text needs
//! (`thresholds.nivel`, `pulse.factor_de_tope`, `load.texto_ahora`,
//! `pulse_roles.celda`/`filas`). The panel photo itself stays a JSON value:
//! gathering lives in Python until RUST-81 ports the pulse.
#![forbid(unsafe_code)]

use serde_json::Value;

use crate::style::{self, Mode};

/// Level thresholds: `(good, regular, sense)` where sense tells whether a
/// higher value is better (`mayor`) or a lower one is (`menor`).
pub const SEMAFORO: &[(&str, f64, f64, bool)] = &[
    ("carga", 0.75, 1.5, false),
    ("memoria", 45.0, 25.0, true),
    ("gate_espera_p50", 1.0, 3.0, false),
    ("gate_espera_p90", 3.0, 10.0, false),
    ("gate_dura_p50", 3.0, 5.0, false),
    ("gate_dura_p90", 5.0, 10.0, false),
    ("flaky", 0.0, 2.0, false),
    ("primera_pasada", 70.0, 50.0, true),
    ("dur_sesion_p50", 12.0, 20.0, false),
    ("atasco", 1.0, 2.0, false),
    ("atraso", 1.0, 2.0, false),
    ("cpu_panel", 50.0, 100.0, false),
];

/// Traffic-light level for a value already in `SEMAFORO` units.
///
/// Missing data is `ciego`: no data is never bad data.
pub fn nivel(clave: &str, valor: Option<f64>) -> &'static str {
    let valor = match valor {
        Some(v) if v.is_finite() => v,
        _ => return "ciego",
    };
    let Some((_, bueno, regular, mayor)) = SEMAFORO.iter().find(|(k, _, _, _)| *k == clave) else {
        return "ciego";
    };
    let (bueno, regular, mayor) = (*bueno, *regular, *mayor);
    if mayor {
        if valor >= bueno {
            "bueno"
        } else if valor >= regular {
            "regular"
        } else {
            "malo"
        }
    } else if valor <= bueno {
        "bueno"
    } else if valor <= regular {
        "regular"
    } else {
        "malo"
    }
}

/// `7.6`, `15,2 m`, `1K`: one decimal under 1000, K/M/B/T above.
pub fn format_num(valor: &Value) -> String {
    let num = match valor {
        Value::Null => return "—".to_string(),
        Value::Bool(_) => return "—".to_string(),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => return s.clone(),
        _ => {
            return valor.as_str().unwrap_or("?").to_string();
        }
    };
    if !num.is_finite() {
        return "—".to_string();
    }
    if num.abs() < 1000.0 {
        return strip_decimal(&format!("{num:.1}"));
    }
    let rounded = parse_3g(&format_3g(num));
    for (divisor, sufijo) in [(1e12, "T"), (1e9, "B"), (1e6, "M"), (1e3, "K")] {
        if rounded.abs() >= divisor {
            return format!("{}{}", format_3g(rounded / divisor), sufijo).replace('.', ",");
        }
    }
    format_shortest(rounded)
}

/// `0.675` as `68%`; `—` without data.
fn format_pct(tasa: &Value) -> String {
    let tasa = match tasa {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        _ => None,
    };
    match tasa {
        Some(t) if t.is_finite() => {
            format!("{}%", (t * 100.0).round_ties_even() as i64)
        }
        _ => "—".to_string(),
    }
}

/// Full name unless it does not fit the total width.
pub fn short_name(texto: &str, width: usize) -> String {
    if style::visible_width(texto) <= width {
        return texto.to_string();
    }
    let kept: String = texto.chars().take(width.saturating_sub(1)).collect();
    format!("{kept}…")
}

/// `—`/`CIEGO` placeholders: `None` never renders as zero.
pub fn datum(valor: &Value, fmt: fn(&Value) -> String, ciego: &str) -> String {
    if valor.is_null() {
        return ciego.to_string();
    }
    fmt(valor)
}

/// A token share as percent, `ciego` without data.
pub fn pct_token(valor: &Value) -> String {
    match valor {
        Value::Null => format_pct(&Value::Null),
        Value::Bool(b) => format_pct(&Value::from(if *b { 0.01 } else { 0.0 })),
        Value::Number(n) => match n.as_f64() {
            Some(v) => format_pct(&Value::from(v / 100.0)),
            None => format_pct(&Value::Null),
        },
        _ => format_pct(&Value::Null),
    }
}

/// `PO✓ 2/3` cell, `CIEGO:sesiones` without a sample.
pub fn celda_sesiones(sesiones: &Value, mode: Option<Mode>) -> String {
    if sesiones
        .get("ciego")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || sesiones.is_null()
    {
        return "CIEGO:sesiones".to_string();
    }
    let mut texto = if sesiones
        .get("po_vivo")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        "PO✓ ".to_string()
    } else {
        "PO✗ ".to_string()
    };
    texto.push_str(&format!(
        "{}/{}",
        sesiones.get("activos").and_then(Value::as_u64).unwrap_or(0),
        sesiones
            .get("registrados")
            .and_then(Value::as_u64)
            .unwrap_or(0)
    ));
    if sesiones
        .get("alerta")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        let marca = style::mark(Some("regular"), mode);
        if !marca.is_empty() {
            texto = format!("{marca}{texto}");
        }
        return style::paint(&texto, style::level_color("regular"), false, false, mode);
    }
    texto
}

fn strip_decimal(texto: &str) -> String {
    let texto = texto.replace('.', ",");
    let texto = texto.trim_end_matches('0').trim_end_matches(',');
    if texto.is_empty() || texto == "-0" {
        "0".to_string()
    } else {
        texto.to_string()
    }
}

/// Shortest round-trip text of a finite float, like Python `str(float)`.
fn format_shortest(x: f64) -> String {
    if x == x.trunc() && x.abs() < 1e16 {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}

/// Three significant digits, like Python `f"{x:.3g}"`.
fn format_3g(x: f64) -> String {
    if x == 0.0 {
        return "0".to_string();
    }
    let exp = x.abs().log10().floor() as i32;
    let factor = 10f64.powi(2 - exp);
    let rounded = (x * factor).round_ties_even() / factor;
    if !(-4..3).contains(&exp) {
        let mant = rounded / 10f64.powi(exp);
        let mut texto = format!("{mant:.2}");
        while texto.ends_with('0') {
            texto.pop();
        }
        if texto.ends_with('.') {
            texto.pop();
        }
        return format!("{texto}e{:+03}", exp);
    }
    let decimals = (2 - exp).max(0) as usize;
    let mut texto = format!("{rounded:.decimals$}");
    if texto.contains('.') {
        while texto.ends_with('0') {
            texto.pop();
        }
        if texto.ends_with('.') {
            texto.pop();
        }
    }
    texto
}

fn parse_3g(texto: &str) -> f64 {
    texto.parse::<f64>().unwrap_or(f64::NAN)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn num_formats_counts_and_suffixes() {
        assert_eq!(format_num(&json!(2)), "2");
        assert_eq!(format_num(&Value::Null), "—");
        assert_eq!(format_num(&json!(true)), "—");
        assert_eq!(format_num(&json!(7.6)), "7,6");
        assert_eq!(format_num(&json!(1500)), "1,5K");
    }

    #[test]
    fn semaphore_levels_match_thresholds() {
        assert_eq!(nivel("carga", Some(0.5)), "bueno");
        assert_eq!(nivel("carga", Some(2.0)), "malo");
        assert_eq!(nivel("carga", None), "ciego");
        assert_eq!(nivel("primera_pasada", Some(100.0)), "bueno");
        assert_eq!(nivel("atasco", Some(0.5)), "bueno");
        assert_eq!(nivel("atasco", Some(3.0)), "malo");
    }
}
