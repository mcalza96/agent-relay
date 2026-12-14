//! Per-PR efficiency block (PANEL-EFICIENCIA-PR): one compact table per
//! project over the `prs` photo entries.
//!
//! The numbers arrive as JSON from `metricas::por_pr`; this module only
//! draws them. A missing datum keeps the honest rule of the roles block:
//! `ciego` when the source never delivered, `sin tarifa` with tokens but no
//! price, `sin dato` anywhere else — never `0`.
#![forbid(unsafe_code)]

use super::format::{format_num, short_name};
use crate::style::{self, Column, Mode};
use serde_json::Value;

/// Honest keyword of a null role cell from its reason.
fn keyword(razon: &Value) -> String {
    match razon.as_str().unwrap_or("") {
        r if r.starts_with("ciego") => "ciego".to_string(),
        r if r.starts_with("sin tarifa") => "sin tarifa".to_string(),
        _ => "sin dato".to_string(),
    }
}

/// USD amount: full dollars through the panel formatter, cents with two
/// decimals, anything smaller with six (a real mill cost never reads `$0`).
fn fmt_usd(u: f64) -> String {
    if u >= 1.0 {
        format!("${}", format_num(&Value::from(u)))
    } else if u >= 0.01 {
        format!("${u:.2}")
    } else {
        format!("${u:.6}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    }
}

/// Token cell: the count, or why it misses.
fn celda_tokens(fila: &Value, rol: &str) -> String {
    let dato = fila.get(rol).unwrap_or(&Value::Null);
    match dato.get("tokens") {
        Some(v) if !v.is_null() => format_num(v),
        _ => keyword(dato.get("razon").unwrap_or(&Value::Null)),
    }
}

/// USD cell: the price, `sin tarifa` with tokens but no price, or why it
/// misses.
fn celda_usd(fila: &Value, rol: &str) -> String {
    let dato = fila.get(rol).unwrap_or(&Value::Null);
    match dato.get("usd").and_then(Value::as_f64) {
        Some(u) if u.is_finite() => fmt_usd(u),
        _ => {
            if dato.get("tokens").is_some_and(|t| !t.is_null()) {
                "sin tarifa".to_string()
            } else {
                keyword(dato.get("razon").unwrap_or(&Value::Null))
            }
        }
    }
}

/// Total USD cell of a row or median.
fn celda_total(fila: &Value) -> String {
    match fila.get("usd_total").and_then(Value::as_f64) {
        Some(u) if u.is_finite() => fmt_usd(u),
        _ => {
            let razones: Vec<&str> = ["dev", "pm", "po"]
                .iter()
                .filter_map(|r| fila.get(r)?.get("razon")?.as_str())
                .collect();
            if razones.iter().any(|r| r.starts_with("ciego")) {
                "ciego".to_string()
            } else {
                "sin dato".to_string()
            }
        }
    }
}

/// Returns by cause, or `—` when none was ever attributed.
fn celda_devoluciones(fila: &Value) -> String {
    let causas = fila
        .get("devoluciones")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if causas.is_empty() {
        return "—".to_string();
    }
    let mut partes: Vec<String> = causas
        .iter()
        .map(|(c, n)| format!("{c}={}", n.as_u64().unwrap_or(0)))
        .collect();
    partes.sort();
    partes.join(",")
}

/// Dev sessions, naming the blind ones instead of hiding them.
fn celda_sesiones(fila: &Value) -> String {
    let n = fila
        .get("sesiones_dev")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let ciegas = fila
        .get("sesiones_sin_lectura")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if ciegas > 0 {
        format!("{n} ({ciegas} sin lectura)")
    } else {
        format!("{n}")
    }
}

/// Net lines, signed; `sin dato` when git did not answer.
fn celda_lineas(fila: &Value) -> String {
    match fila.get("lineas_netas").and_then(Value::as_i64) {
        Some(n) => format!("{n:+}"),
        None => "sin dato".to_string(),
    }
}

/// Launch-to-merge time, or `abierta` for an open PR.
fn celda_tiempo(fila: &Value) -> String {
    if fila.get("estado").and_then(Value::as_str) == Some("abierta")
        && fila.get("lanzamiento_merge_h").is_none_or(Value::is_null)
    {
        return "abierta".to_string();
    }
    match fila.get("lanzamiento_merge_h").and_then(Value::as_f64) {
        Some(h) if h.is_finite() => {
            if h < 48.0 {
                format!("{}h", format_num(&Value::from(h)))
            } else {
                format!("{}d", format_num(&Value::from(h / 24.0)))
            }
        }
        _ => "sin dato".to_string(),
    }
}

fn fila_tabla(fila: &Value, pr: String, ticket: String) -> Vec<(String, String)> {
    vec![
        ("pr".to_string(), pr),
        ("ticket".to_string(), ticket),
        ("dev".to_string(), celda_tokens(fila, "dev")),
        ("dev_usd".to_string(), celda_usd(fila, "dev")),
        ("pm".to_string(), celda_tokens(fila, "pm")),
        ("pm_usd".to_string(), celda_usd(fila, "pm")),
        ("po".to_string(), celda_tokens(fila, "po")),
        ("po_usd".to_string(), celda_usd(fila, "po")),
        ("total".to_string(), celda_total(fila)),
        ("ses".to_string(), celda_sesiones(fila)),
        ("devol".to_string(), celda_devoluciones(fila)),
        ("lin".to_string(), celda_lineas(fila)),
        ("t".to_string(), celda_tiempo(fila)),
    ]
}

/// One project PRs table plus its median row over the merged ones.
pub fn block_prs(foto: &Value, width: usize, mode: Option<Mode>) -> Vec<String> {
    let cols = [
        Column {
            key: "pr",
            width: 7,
            right: false,
        },
        Column {
            key: "ticket",
            width: 8,
            right: false,
        },
        Column {
            key: "dev",
            width: 6,
            right: true,
        },
        Column {
            key: "dev_usd",
            width: 7,
            right: true,
        },
        Column {
            key: "pm",
            width: 5,
            right: true,
        },
        Column {
            key: "pm_usd",
            width: 7,
            right: true,
        },
        Column {
            key: "po",
            width: 5,
            right: true,
        },
        Column {
            key: "po_usd",
            width: 7,
            right: true,
        },
        Column {
            key: "total",
            width: 7,
            right: true,
        },
        Column {
            key: "ses",
            width: 3,
            right: true,
        },
        Column {
            key: "devol",
            width: 9,
            right: false,
        },
        Column {
            key: "lin",
            width: 5,
            right: true,
        },
        Column {
            key: "t",
            width: 6,
            right: true,
        },
    ];
    let mut lineas = Vec::new();
    let proyectos = foto
        .get("prs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if proyectos.is_empty() {
        return lineas;
    }
    lineas.push(String::new());
    lineas.push(style::paint("PRS", Some(style::ACCENT), true, false, mode));
    for proyecto in &proyectos {
        let nombre = proyecto.get("nombre").and_then(Value::as_str).unwrap_or("");
        let Some(bloque) = proyecto.get("bloque").filter(|b| !b.is_null()) else {
            lineas.push(style::cut(
                &format!("{nombre}  sin datos de PRs"),
                width,
                mode,
            ));
            continue;
        };
        lineas.push(style::paint(nombre, Some(style::ACCENT), true, false, mode));
        let filas_json = bloque
            .get("filas")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if filas_json.is_empty() {
            lineas.push(style::cut("sin PRs", width, mode));
            continue;
        }
        let mut tabla: Vec<Vec<(String, String)>> = vec![cols
            .iter()
            .map(|c| (c.key.to_string(), c.key.to_string()))
            .collect()];
        for fila in &filas_json {
            let pr = fila
                .get("pr")
                .and_then(Value::as_i64)
                .map_or_else(|| "—".to_string(), |n| format!("#{n}"));
            let ticket = fila
                .get("ticket")
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .map_or_else(|| "—".to_string(), |t| short_name(t, 20));
            tabla.push(fila_tabla(fila, pr, ticket));
        }
        let mediana = bloque.get("mediana").unwrap_or(&Value::Null);
        if mediana.get("n").and_then(Value::as_u64).unwrap_or(0) > 0 {
            let n = mediana.get("n").and_then(Value::as_u64).unwrap_or(0);
            tabla.push(fila_tabla(mediana, "mediana".to_string(), format!("n={n}")));
        }
        lineas.extend(style::table(&cols, &tabla, width, " ", mode));
        // Reasons behind the honest cells, deduped; the numbers stand.
        let mut razones: Vec<String> = Vec::new();
        for fila in &filas_json {
            for rol in ["dev", "pm", "po"] {
                if let Some(r) = fila
                    .get(rol)
                    .and_then(|d| d.get("razon"))
                    .and_then(Value::as_str)
                {
                    let texto = format!("{rol}: {r}");
                    if !razones.contains(&texto) {
                        razones.push(texto);
                    }
                }
            }
        }
        for razon in razones {
            lineas.push(style::cut(&format!("  ~ {razon}"), width, mode));
        }
    }
    lineas
}
