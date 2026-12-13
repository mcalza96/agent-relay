//! Global view: machine-state table.
#![forbid(unsafe_code)]

use super::format::{format_num, nivel};
use crate::style::{self, Column, Mode};
use serde_json::Value;

/// Scale of one machine-state bar: color, mode and full value.
pub struct RowGauge {
    /// Bar color, if the level maps to one.
    pub color: Option<u8>,
    /// Text mode for the bar cells.
    pub mode: Option<Mode>,
    /// Value that fills the bar.
    pub total: f64,
}

fn machine_state_row(
    recurso: &str,
    valor: Option<f64>,
    level: &str,
    tend: &str,
    ciego: &str,
    gauge: RowGauge,
) -> Vec<(String, String)> {
    vec![
        ("recurso".to_string(), recurso.to_string()),
        (
            "uso".to_string(),
            match valor {
                None => "CIEGO:carga".to_string(),
                Some(v) => format!("{} %", format_num(&Value::from(v))),
            },
        ),
        (
            "barra".to_string(),
            match valor {
                None => String::new(),
                Some(v) => style::bar(Some(v), Some(gauge.total), gauge.color, gauge.mode, 8),
            },
        ),
        ("estado".to_string(), {
            let marca = format!("{}{tend}", style::mark(Some(level), gauge.mode));
            if marca.is_empty() {
                ciego.to_string()
            } else {
                marca
            }
        }),
    ]
}

pub fn block_machine_table(
    maquina: &Value,
    width: usize,
    mode: Option<Mode>,
    gates: &Value,
) -> Vec<String> {
    let cols = [
        Column {
            key: "recurso",
            width: 9,
            right: false,
        },
        Column {
            key: "uso",
            width: 22,
            right: false,
        },
        Column {
            key: "barra",
            width: 8,
            right: false,
        },
        Column {
            key: "estado",
            width: 9,
            right: false,
        },
    ];
    let width = width.max(1);
    let m = if maquina
        .get("cubierto")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        maquina
    } else {
        &Value::Null
    };
    let (carga, ncpu, quince) = (
        m.get("carga_1m").and_then(Value::as_f64),
        m.get("ncpu").and_then(Value::as_f64),
        m.get("carga_15m").and_then(Value::as_f64),
    );
    let pct = match (carga, ncpu) {
        (Some(c), Some(n)) if n != 0.0 => Some(c / n * 100.0),
        _ => None,
    };
    let level = nivel("carga", pct.map(|p| p / 100.0));
    let tend = match (carga, quince) {
        (Some(c), Some(q)) if c > q => "↑",
        (Some(c), Some(q)) if c < q => "↓",
        (Some(_), Some(_)) => "=",
        _ => "",
    };
    let mut filas = vec![machine_state_row(
        "CPU",
        pct,
        level,
        tend,
        "CIEGO:carga",
        RowGauge {
            color: style::level_color(level),
            mode,
            total: 100.0,
        },
    )];
    let (total, libre, rec) = (
        m.get("mem_total_mb").and_then(Value::as_f64),
        m.get("mem_libre_mb").and_then(Value::as_f64),
        m.get("mem_recuperable_mb").and_then(Value::as_f64),
    );
    let usado = match (total, libre, rec) {
        (Some(t), Some(l), Some(r)) if t != 0.0 => Some((t - l - r) / t * 100.0),
        _ => None,
    };
    let mem_level = nivel("memoria", usado);
    filas.push(machine_state_row(
        "memoria",
        usado,
        mem_level,
        "",
        "=",
        RowGauge {
            color: style::level_color(mem_level),
            mode,
            total: 100.0,
        },
    ));
    let mut grupos: Vec<(String, (f64, f64))> = Vec::new();
    if let Some(top) = m.get("top").and_then(Value::as_array) {
        for p in top {
            let clave = p
                .get("dueno")
                .or_else(|| p.get("ticket"))
                .or_else(|| p.get("rol"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("otro")
                .to_string();
            match grupos.iter_mut().find(|(k, _)| *k == clave) {
                Some((_, par)) => {
                    par.0 += p.get("cpu").and_then(Value::as_f64).unwrap_or(0.0);
                    par.1 += p.get("rss_mb").and_then(Value::as_f64).unwrap_or(0.0);
                }
                None => grupos.push((
                    clave,
                    (
                        p.get("cpu").and_then(Value::as_f64).unwrap_or(0.0),
                        p.get("rss_mb").and_then(Value::as_f64).unwrap_or(0.0),
                    ),
                )),
            }
        }
    }
    if grupos.is_empty() {
        filas.push(vec![
            ("recurso".to_string(), "procesos".to_string()),
            ("uso".to_string(), "CIEGO:carga".to_string()),
        ]);
    }
    grupos.sort_by(|a, b| {
        b.1 .0
            .partial_cmp(&a.1 .0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for (clave, (cpu, mb)) in grupos.iter().take(5) {
        filas.push(vec![
            ("recurso".to_string(), "procesos".to_string()),
            (
                "uso".to_string(),
                format!(
                    "{clave} · {}% · {} MB",
                    format_num(&Value::from(*cpu)),
                    format_num(&Value::from(*mb)),
                ),
            ),
            ("estado".to_string(), "=".to_string()),
        ]);
    }
    let g = if !gates.is_null() { gates } else { &m["gates"] };
    let (c, t, e) = (
        g.get("corriendo").and_then(Value::as_u64),
        g.get("tope").and_then(Value::as_u64),
        g.get("encolados").and_then(Value::as_u64),
    );
    let uso = if g.get("ciego").and_then(Value::as_bool).unwrap_or(false)
        || c.is_none()
        || t.is_none()
        || e.is_none()
    {
        "CIEGO:gates".to_string()
    } else {
        let (c, t, e) = (c.unwrap_or(0), t.unwrap_or(0), e.unwrap_or(0));
        let mut s = format!("{c}/{t} corriendo · {e} en cola");
        let huerfanos = g.get("huérfanos").and_then(Value::as_u64).unwrap_or(0);
        if huerfanos > 0 {
            s.push_str(&format!(" · {huerfanos} huérfanos"));
        }
        let en_pausados = g.get("en_pausados").and_then(Value::as_u64).unwrap_or(0);
        if en_pausados > 0 {
            s.push_str(&format!(" · {en_pausados} en proyectos pausados"));
        }
        if let Some(min) = g.get("mas_antiguo_min").and_then(Value::as_f64) {
            s.push_str(&format!(
                " · más antiguo {} min",
                format_num(&Value::from(min))
            ));
        }
        s
    };
    let alerta = g.get("alerta").and_then(Value::as_bool).unwrap_or(false);
    let barra_g = if uso == "CIEGO:gates" {
        String::new()
    } else {
        style::bar(
            c.map(|v| v as f64),
            t.map(|v| v as f64),
            Some(style::ACCENT),
            mode,
            8,
        )
    };
    filas.push(vec![
        ("recurso".to_string(), "gates".to_string()),
        ("uso".to_string(), uso.clone()),
        ("barra".to_string(), barra_g),
        (
            "estado".to_string(),
            if uso == "CIEGO:gates" {
                "=".to_string()
            } else {
                let marca = style::mark(if alerta { Some("regular") } else { None }, mode);
                if marca.is_empty() {
                    "=".to_string()
                } else {
                    marca
                }
            },
        ),
    ]);
    let mut lineas = vec![style::paint(
        "MAQUINA",
        Some(style::ACCENT),
        true,
        false,
        mode,
    )];
    lineas.extend(style::table(&cols, &filas, width, " ", mode));
    lineas
}
