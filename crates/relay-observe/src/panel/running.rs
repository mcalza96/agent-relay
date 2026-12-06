//! Single-project view: stuck queues and open requests.
#![forbid(unsafe_code)]

use super::cells::{stuck_level, with_mark, GATE_WAIT_S};
use super::format::{format_duration, format_num};
use crate::style::{self, Column, Mode};
use serde_json::Value;

pub fn block_stuck(foto: &Value, mode: Option<Mode>) -> Vec<String> {
    let ata = &foto["ahora"]["atascos"];
    let mut filas = vec![style::paint(
        "ATASCOS",
        Some(style::ACCENT),
        true,
        false,
        mode,
    )];
    for (clave, plantilla, buzon) in [
        (
            "buzones",
            "buzón {buzon}: {sin_leer} sin leer {min} min",
            true,
        ),
        ("lineas_quietas", "línea {linea} quieta {min} min", false),
        ("pedidos_varados", "pedido {id} {min} min", false),
    ] {
        let items = ata.get(clave).and_then(Value::as_array);
        for item in items.into_iter().flatten() {
            let minutos = item.get("minutos").and_then(Value::as_f64);
            let texto = plantilla
                .replace(
                    "{buzon}",
                    item.get("buzon").and_then(Value::as_str).unwrap_or(""),
                )
                .replace("{sin_leer}", &format_num(&item["sin_leer"]))
                .replace(
                    "{linea}",
                    item.get("linea").and_then(Value::as_str).unwrap_or(""),
                )
                .replace("{id}", item.get("id").and_then(Value::as_str).unwrap_or(""))
                .replace("{min}", &format_num(&item["minutos"]));
            filas.push(with_mark(&texto, stuck_level(minutos, buzon), mode));
        }
    }
    if filas.len() == 1 {
        filas.push(style::paint("sin atascos", None, false, true, mode));
    }
    filas
}

pub fn block_running(foto: &Value, mode: Option<Mode>) -> Vec<String> {
    let cols = [
        Column {
            key: "ticket",
            width: 16,
            right: false,
        },
        Column {
            key: "pr",
            width: 6,
            right: true,
        },
        Column {
            key: "pm",
            width: 12,
            right: false,
        },
        Column {
            key: "etapa",
            width: 11,
            right: false,
        },
        Column {
            key: "hace",
            width: 7,
            right: true,
        },
    ];
    let width: usize = cols.iter().map(|c| c.width).sum();
    let mut filas: Vec<Vec<(String, String)>> = Vec::new();
    let abierta = foto["ahora"].get("en_curso").and_then(Value::as_array);
    for r in abierta.into_iter().flatten() {
        let fase = r.get("etapa").and_then(Value::as_str).unwrap_or("");
        let minutos = r.get("minutos").and_then(Value::as_f64);
        let mut marca = String::new();
        if fase == "devuelta" {
            marca = style::mark(Some("malo"), mode);
        } else if fase == "gate cola" && minutos.unwrap_or(0.0) * 60.0 > GATE_WAIT_S {
            marca = style::mark(Some("regular"), mode);
        } else if fase == "buzón" || fase == "línea" {
            marca = style::mark(Some(stuck_level(minutos, fase == "buzón")), mode);
        }
        let etapa = if marca.is_empty() {
            fase.to_string()
        } else {
            format!("{marca} {fase}")
        };
        let pr = match r.get("pr") {
            Some(Value::Number(n)) => {
                let s = n.to_string();
                if s == "0" || s == "0.0" {
                    "—".to_string()
                } else {
                    format!("#{s}")
                }
            }
            Some(Value::String(s)) if !s.is_empty() => {
                format!("#{s}")
            }
            _ => "—".to_string(),
        };
        filas.push(vec![
            (
                "ticket".to_string(),
                r.get("ticket")
                    .and_then(Value::as_str)
                    .unwrap_or("—")
                    .to_string(),
            ),
            ("pr".to_string(), pr),
            (
                "pm".to_string(),
                r.get("pm")
                    .and_then(Value::as_str)
                    .unwrap_or("—")
                    .to_string(),
            ),
            ("etapa".to_string(), etapa),
            (
                "hace".to_string(),
                match minutos {
                    None => "—".to_string(),
                    Some(m) => format_duration(&Value::from(m * 60.0)),
                },
            ),
        ]);
    }
    let titulo = style::paint(
        &format!("EN CURSO · {} pedidos abiertos", filas.len()),
        Some(style::ACCENT),
        true,
        false,
        mode,
    );
    let fases: Vec<&str> = filas
        .iter()
        .filter_map(|f| {
            f.iter()
                .find(|(k, _)| k == "etapa")
                .map(|(_, v)| v.as_str())
        })
        .collect();
    let mut lineas = vec![titulo];
    // Exact membership on the painted stage: a marked `gate cola` row does
    // not trigger the idle line, mirroring the Python set check.
    if fases.contains(&"gate cola") && !fases.contains(&"gate corre") {
        lineas.push(style::paint(
            "ocioso: gate sin corriendo con cola",
            None,
            false,
            true,
            mode,
        ));
    }
    lineas.extend(style::table(&cols, &filas, width, " ", mode));
    lineas
}
