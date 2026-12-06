//! Global view: machine paragraph and the projects table.
#![forbid(unsafe_code)]

use super::format::{celda_sesiones, datum, filas_sesiones, format_num, nivel};
use crate::style::{self, Column, Mode};
use serde_json::Value;

/// Default project capacity when the photo carries none.
pub const DEFAULT_CAPACITY: f64 = 12.0;

/// `12.5` with a comma decimal; `—` without data.
fn plain(valor: &Value) -> String {
    match valor.as_f64() {
        Some(v) => {
            let texto = format!("{v:.1}").replace('.', ",");
            let texto = texto.trim_end_matches('0').trim_end_matches(',');
            if texto.is_empty() {
                "—".to_string()
            } else {
                texto.to_string()
            }
        }
        None => "—".to_string(),
    }
}

pub fn block_machine(maquina: &Value, mode: Option<Mode>) -> Vec<String> {
    let empty = maquina.is_null()
        || !maquina
            .get("cubierto")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    let m = if empty { &Value::Null } else { maquina };
    let ncpu = m.get("ncpu").and_then(Value::as_f64);
    let carga = m.get("carga_1m").and_then(Value::as_f64);
    let n = nivel(
        "carga",
        match (carga, ncpu) {
            (Some(c), Some(n)) if n != 0.0 => Some(c / n),
            _ => None,
        },
    );
    let barra = style::bar(carga, ncpu, style::level_color(n), mode, 8);
    let mut filas = vec![
        style::paint("MAQUINA", Some(style::ACCENT), true, false, mode)
            + &format!(
                " · carga 1/5/15 sobre {} CPU",
                datum(&m["ncpu"], format_num, "CIEGO:carga")
            ),
        format!(
            "1m {}  5m {}  15m {}{}",
            datum(&m["carga_1m"], format_num, "CIEGO:carga"),
            datum(&m["carga_5m"], format_num, "CIEGO:carga"),
            datum(&m["carga_15m"], format_num, "CIEGO:carga"),
            if barra.is_empty() {
                String::new()
            } else {
                format!("  {barra}")
            },
        ),
    ];
    let (total, libre, rec) = (
        m.get("mem_total_mb").and_then(Value::as_f64),
        m.get("mem_libre_mb").and_then(Value::as_f64),
        m.get("mem_recuperable_mb").and_then(Value::as_f64),
    );
    match (total, libre, rec) {
        (Some(t), Some(l), Some(r)) if t != 0.0 => {
            // Paragraph block shows free memory, not used: the bar shares
            // the same scale so the project table stays comparable.
            let disp = (l + r) / t * 100.0;
            let b = style::bar(
                Some(disp),
                Some(100.0),
                style::level_color(nivel("memoria", Some(disp))),
                mode,
                8,
            );
            filas.push(format!(
                "mem libre {} / {} MB · recuperable {} MB{}",
                plain(&Value::from(l)),
                plain(&Value::from(t)),
                plain(&Value::from(r)),
                if b.is_empty() {
                    String::new()
                } else {
                    format!("  {b}")
                },
            ));
        }
        _ => filas.push("memoria CIEGO:carga".to_string()),
    }
    match m.get("top").and_then(Value::as_array) {
        Some(top) if !top.is_empty() => {
            let partes: Vec<String> = top
                .iter()
                .map(|p| {
                    format!(
                        "{} {}% {} MB",
                        p.get("nombre").and_then(Value::as_str).unwrap_or(""),
                        plain(&p["cpu"]),
                        plain(&p["rss_mb"]),
                    )
                })
                .collect();
            filas.push(format!("top {}", partes.join(" · ")));
        }
        _ => filas.push("top CIEGO:carga".to_string()),
    }
    filas
}

pub fn project_rows(
    resumenes: &[Value],
    width: usize,
    mode: Option<Mode>,
    seleccion: Option<usize>,
    abierta: Option<usize>,
) -> Vec<String> {
    let con_cola = resumenes.iter().any(|r| {
        let g = &r["gates"];
        g.get("encolados").and_then(Value::as_u64).unwrap_or(0) > 0
            || g.get("ciego").and_then(Value::as_bool).unwrap_or(false)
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
    for (i, r) in resumenes.iter().enumerate() {
        let g = &r["gates"];
        let n = g.get("encolados").and_then(Value::as_u64).unwrap_or(0);
        let txt = format!("{n}·{}m", format_num(&g["antiguo_min"]));
        let tope = r.get("tope").and_then(Value::as_f64);
        let cola = if g.get("ciego").and_then(Value::as_bool).unwrap_or(false) {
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
            celda_sesiones(&r["sesiones"], mode),
            datum(&r["suites"], format_num, "CIEGO:carga"),
        ];
        if con_cola {
            vals.push(cola);
        }
        vals.extend([
            format_num(&r["atascos"]),
            format_num(&r["prs_espera"]),
            format_num(&r["merges_hoy"]),
            barra,
        ]);
        if Some(i) == seleccion {
            vals[0] = format!("> {}", vals[0]);
        }
        filas.push(
            cols.iter()
                .zip(vals)
                .map(|(c, v)| (c.key.to_string(), v))
                .collect(),
        );
    }
    let mut salida = vec![String::new()];
    let tabla = style::table(&cols, &filas, width, " ", mode);
    for (i, linea) in tabla.iter().enumerate() {
        salida.push(style::cut(linea, width, mode));
        if i > 0 {
            if let Some(abierta) = abierta {
                if abierta == i - 1
                    && !resumenes[i - 1]["gates"]
                        .get("ciego")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                {
                    let r = &resumenes[i - 1];
                    for f in filas_sesiones(&r["sesiones"]) {
                        salida.push(style::cut(&f, width, mode));
                    }
                    let mut vivos: Vec<&Value> = r["vivos"]
                        .as_array()
                        .map(|v| v.iter().collect())
                        .unwrap_or_default();
                    vivos.sort_by_key(|v| {
                        (
                            v.get("estado").and_then(Value::as_str) != Some("corriendo"),
                            -(v.get("min").and_then(Value::as_f64).unwrap_or(0.0) as i64),
                        )
                    });
                    for v in vivos {
                        let pr = match v.get("pr") {
                            Some(Value::Number(n)) => format!("#{n}"),
                            Some(Value::String(s)) if !s.is_empty() => {
                                format!("#{s}")
                            }
                            _ => String::new(),
                        };
                        let estado = if v.get("estado").and_then(Value::as_str) == Some("corriendo")
                        {
                            "corre"
                        } else {
                            "cola"
                        };
                        salida.push(style::cut(
                            &format!(
                                "    {:<5} {:<7} {:<9} {:<22} {:<6} {} min",
                                estado,
                                v.get("id").and_then(Value::as_str).unwrap_or(""),
                                v.get("tipo").and_then(Value::as_str).unwrap_or(""),
                                v.get("ticket").and_then(Value::as_str).unwrap_or(""),
                                pr,
                                format_num(&v["min"]),
                            ),
                            width,
                            mode,
                        ));
                    }
                }
            }
        }
    }
    salida
}
