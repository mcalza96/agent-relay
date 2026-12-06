//! Shared table cells for every panel view.
#![forbid(unsafe_code)]

use super::format::nivel;
use crate::style::{self, Column, Mode};
use serde_json::Value;

/// Single-view table columns: `(title, 1h, today)`, title never dropped.
pub const TABLE_COLS: [Column; 4] = [
    Column {
        key: "titulo",
        width: 11,
        right: false,
    },
    Column {
        key: "1h",
        width: 7,
        right: true,
    },
    Column {
        key: "hoy",
        width: 7,
        right: true,
    },
    Column {
        key: "barra",
        width: 9,
        right: false,
    },
];

/// Causes under FLUJO devoluciones, in display order.
pub const FLOW_CAUSES: [&str; 2] = ["rojo-dev", "sin-rojo"];

/// Causes under GATE devoluciones, in display order.
pub const GATE_CAUSES: [&str; 1] = ["rojo-infra"];

/// Minutes a mailbox may wait before it counts as stuck.
pub const MAILBOX_STUCK_MIN: f64 = 15.0;

/// Minutes a line may stay quiet before it counts as stuck.
pub const QUIET_LINE_MIN: f64 = 30.0;

/// Seconds a queued gate run may wait before it counts as stuck.
pub const GATE_WAIT_S: f64 = 900.0;

pub fn minutes(segundos: &Value) -> Option<f64> {
    match segundos {
        Value::Number(n) => n.as_f64().map(|s| s / 60.0),
        Value::Bool(b) => Some(if *b { 1.0 / 60.0 } else { 0.0 }),
        _ => None,
    }
}

pub fn stuck_level(minutos: Option<f64>, mailbox: bool) -> &'static str {
    let umbral = if mailbox {
        MAILBOX_STUCK_MIN
    } else {
        QUIET_LINE_MIN
    };
    nivel("atasco", minutos.map(|m| m / umbral))
}

pub fn with_mark(texto: &str, level: &str, mode: Option<Mode>) -> String {
    let marca = style::mark(Some(level), mode);
    if marca.is_empty() {
        texto.to_string()
    } else {
        format!("{marca} {texto}")
    }
}

/// One fixed-width cell: `ciego` marks missing coverage, never zero.
pub fn cell(
    foto: &Value,
    fuente: &str,
    valor: &Value,
    ventana: &str,
    fmt: fn(&Value) -> String,
    mode: Option<Mode>,
) -> String {
    let _ = mode;
    let cobertura = foto
        .get("cobertura")
        .and_then(|c| c.get(fuente))
        .unwrap_or(&Value::Null);
    let ciego = cobertura
        .get("ciego")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || (ventana == "hoy"
            && !cobertura
                .get("cubre_hoy")
                .and_then(Value::as_bool)
                .unwrap_or(true));
    if !ciego {
        return fmt(valor);
    }
    if valor.is_null() {
        return "ciego".to_string();
    }
    format!("{}*", fmt(valor))
}

/// Look of one table row beyond its values.
pub struct CellStyle {
    /// Header row: accent paint, never dimmed.
    pub acento: bool,
    /// Bold `1h`/`hoy` cells.
    pub negrita: bool,
    /// Trailing bar, blank when empty.
    pub barra: String,
}

impl CellStyle {
    /// Body row without a bar.
    pub fn plain() -> CellStyle {
        CellStyle {
            acento: false,
            negrita: false,
            barra: String::new(),
        }
    }

    /// Accent header row without a bar.
    pub fn header() -> CellStyle {
        CellStyle {
            acento: true,
            negrita: false,
            barra: String::new(),
        }
    }

    /// Body row with a trailing bar.
    pub fn barred(barra: &str) -> CellStyle {
        CellStyle {
            acento: false,
            negrita: false,
            barra: barra.to_string(),
        }
    }
}

/// One painted row of a `1h`/`hoy` table.
pub fn cells(
    titulo: &str,
    uno: &str,
    hoy: &str,
    niveles: (Option<&str>, Option<&str>),
    mode: Option<Mode>,
    style: CellStyle,
) -> Vec<(String, String)> {
    let (u, h) = if style.acento {
        (Some("cabecera"), Some("cabecera"))
    } else {
        niveles
    };
    let dim_u = matches!(u, Some("cabecera" | "ciego")) || uno == "ciego";
    let dim_h = matches!(h, Some("cabecera" | "ciego")) || hoy == "ciego";
    vec![
        (
            "titulo".to_string(),
            style::paint(
                titulo,
                if style.acento {
                    Some(style::ACCENT)
                } else {
                    None
                },
                style.acento,
                !style.acento,
                mode,
            ),
        ),
        (
            "1h".to_string(),
            style::paint(
                &with_mark(uno, u.unwrap_or(""), mode),
                u.and_then(style::level_color),
                style.negrita,
                dim_u,
                mode,
            ),
        ),
        (
            "hoy".to_string(),
            style::paint(
                &with_mark(hoy, h.unwrap_or(""), mode),
                h.and_then(style::level_color),
                style.negrita,
                dim_h,
                mode,
            ),
        ),
        (
            "barra".to_string(),
            if style.barra.is_empty() {
                String::new()
            } else {
                format!(" {}", style.barra)
            },
        ),
    ]
}

pub fn tabla(filas: Vec<Vec<(String, String)>>, mode: Option<Mode>) -> Vec<String> {
    let width: usize = TABLE_COLS.iter().map(|c| c.width).sum();
    style::table(&TABLE_COLS, &filas, width, "", mode)
}
