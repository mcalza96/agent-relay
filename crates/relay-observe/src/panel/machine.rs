//! Global view: the projects table.
#![forbid(unsafe_code)]

use super::format::{celda_sesiones, datum, format_num};
use crate::style::{self, Column, Mode};
use serde_json::Value;

/// Default project capacity when the photo carries none.
pub const DEFAULT_CAPACITY: f64 = 12.0;

pub fn project_rows(resumenes: &[Value], width: usize, mode: Option<Mode>) -> Vec<String> {
    let con_cola = resumenes.iter().any(|r| {
        let g = &r["gates"];
        !r.get("pausado").and_then(Value::as_bool).unwrap_or(false)
            && (g.get("encolados").and_then(Value::as_u64).unwrap_or(0) > 0
                || g.get("ciego").and_then(Value::as_bool).unwrap_or(false))
    });
    let mut cols = vec![
        Column {
            key: "proyecto",
            width: 16,
            right: false,
        },
        Column {
            key: "devs",
            width: 5,
            right: true,
        },
        Column {
            key: "PO/PMs",
            width: 9,
            right: true,
        },
        Column {
            key: "suites",
            width: 6,
            right: true,
        },
    ];
    if con_cola {
        cols.push(Column {
            key: "cola",
            width: 7,
            right: true,
        });
    }
    cols.extend([
        Column {
            key: "atascos",
            width: 8,
            right: true,
        },
        Column {
            key: "PRs en espera",
            width: 14,
            right: true,
        },
        Column {
            key: "mergeadas hoy",
            width: 14,
            right: true,
        },
        Column {
            key: "barra devs/cupo",
            width: 9,
            right: false,
        },
    ]);
    let mut filas: Vec<Vec<(String, String)>> = vec![cols
        .iter()
        .map(|c| (c.key.to_string(), c.key.to_string()))
        .collect()];
    for r in resumenes.iter() {
        let pausado = r.get("pausado").and_then(Value::as_bool).unwrap_or(false);
        let g = &r["gates"];
        let n = g.get("encolados").and_then(Value::as_u64).unwrap_or(0);
        let txt = format!("{n}·{}m", format_num(&g["antiguo_min"]));
        let tope = r.get("tope").and_then(Value::as_f64);
        let cola = if pausado {
            "—".to_string()
        } else if g.get("ciego").and_then(Value::as_bool).unwrap_or(false) {
            "CIEGO:gates".to_string()
        } else if n == 0 {
            "0".to_string()
        } else if tope
            .is_some_and(|t| (g.get("corriendo").and_then(Value::as_u64).unwrap_or(0) as f64) < t)
        {
            format!("{}{txt}", style::mark(Some("regular"), mode))
        } else {
            txt
        };
        let nombre = format!(
            "{} · {}",
            style::paint(
                r.get("nombre").and_then(Value::as_str).unwrap_or(""),
                Some(style::ACCENT),
                true,
                false,
                mode
            ),
            std::path::Path::new(r.get("gestion").and_then(Value::as_str).unwrap_or(""))
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(""),
        );
        let cupo = r
            .get("cupo")
            .and_then(Value::as_f64)
            .unwrap_or(DEFAULT_CAPACITY);
        let barra = style::bar(
            r.get("devs").and_then(Value::as_f64),
            Some(cupo),
            Some(style::ACCENT),
            mode,
            8,
        );
        let mut vals = vec![
            nombre,
            format_num(&r["devs"]),
            if pausado {
                "pausado".to_string()
            } else {
                celda_sesiones(&r["sesiones"], mode)
            },
            datum(&r["suites"], format_num, "CIEGO:carga"),
        ];
        if con_cola {
            vals.push(cola);
        }
        vals.extend([
            if pausado {
                "—".to_string()
            } else {
                format_num(&r["atascos"])
            },
            format_num(&r["prs_espera"]),
            format_num(&r["merges_hoy"]),
            barra,
        ]);
        filas.push(
            cols.iter()
                .zip(vals)
                .map(|(c, v)| (c.key.to_string(), v))
                .collect(),
        );
    }
    let mut salida = vec![String::new()];
    let tabla = style::table(&cols, &filas, width, " ", mode);
    for linea in tabla.iter() {
        salida.push(style::cut(linea, width, mode));
    }
    // One line per request refused at launch, with its motive and fix.
    for r in resumenes {
        let Some(items) = r.get("rechazados").and_then(Value::as_array) else {
            continue;
        };
        let nombre = relay_core::json::texto(r, "nombre");
        for it in items {
            salida.push(style::cut(
                &format!(
                    "rechazado: {nombre} {} ({}): {} — {}",
                    relay_core::json::texto(it, "ticket"),
                    relay_core::json::texto(it, "pedido"),
                    relay_core::json::texto(it, "motivo"),
                    relay_core::json::texto(it, "arreglo")
                ),
                width,
                mode,
            ));
        }
    }
    salida
}
