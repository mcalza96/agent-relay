//! Global view: compact role rows.
#![forbid(unsafe_code)]

use super::format::{format_num, pct_token, short_name};
use crate::style::{self, Column, Mode};
use serde_json::Value;

/// Default role group name for the owner mailbox.
pub const OWNER_GROUP: &str = "PO";

fn usd_filas(filas: &[&Value], ventana: &str) -> String {
    if filas.is_empty() {
        return "CIEGO".to_string();
    }
    let mut total = 0.0;
    for f in filas {
        match f
            .get(ventana)
            .and_then(|v| v.get("costo_usd"))
            .and_then(Value::as_f64)
        {
            Some(c) => total += c,
            None => return "CIEGO".to_string(),
        }
    }
    format!("${}", format_num(&Value::from(total)))
}

fn suma_tokens(filas: &[&Value], ventana: &str) -> (bool, f64) {
    let mut total = 0.0;
    let mut vacio = true;
    for f in filas {
        if f.get("ciego").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        vacio = false;
        total += f
            .get(ventana)
            .and_then(|v| v.get("tokens"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
    }
    (vacio, total)
}

pub fn block_roles(
    foto: &Value,
    width: usize,
    mode: Option<Mode>,
    seleccion: usize,
    abierta: Option<usize>,
) -> Vec<String> {
    let cols = [
        Column {
            key: "rol",
            width: 11,
            right: false,
        },
        Column {
            key: "detalle",
            width: 22,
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
            width: 7,
            right: false,
        },
        Column {
            key: "caché %",
            width: 8,
            right: true,
        },
        Column {
            key: "USD hoy",
            width: 8,
            right: true,
        },
        Column {
            key: "USD mes",
            width: 8,
            right: true,
        },
    ];
    let mes = foto.get("mes").unwrap_or(&Value::Null);
    let mut lineas = vec![
        String::new(),
        style::paint(
            "ROLES  ↑↓ elige · Enter expande",
            Some(style::ACCENT),
            true,
            false,
            mode,
        ),
    ];
    let proyectos = foto
        .get("proyectos")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut cursor = proyectos.len();
    let roles = foto
        .get("roles")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for proyecto in &roles {
        lineas.push(style::paint(
            proyecto.get("nombre").and_then(Value::as_str).unwrap_or(""),
            Some(style::ACCENT),
            true,
            false,
            mode,
        ));
        let filas: Vec<&Value> = proyecto
            .get("filas")
            .and_then(Value::as_array)
            .map(|a| a.iter().collect())
            .unwrap_or_default();
        let mut grupos: std::collections::BTreeMap<&str, Vec<&Value>> =
            std::collections::BTreeMap::new();
        for f in &filas {
            let rol = f
                .get("rol")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            let clave = if rol.starts_with("po") {
                OWNER_GROUP
            } else if rol.starts_with("pm") {
                "PM"
            } else {
                "DEV"
            };
            grupos.entry(clave).or_default().push(*f);
        }
        let todas: Vec<&Value> = filas.clone();
        let (_, total_hoy) = suma_tokens(&todas, "hoy");
        let mut tabla_filas: Vec<Vec<(String, String)>> = vec![cols
            .iter()
            .map(|c| (c.key.to_string(), c.key.to_string()))
            .collect()];
        for rol in [OWNER_GROUP, "PM", "DEV"] {
            let detalle = grupos.get(rol).cloned().unwrap_or_default();
            let ciego = detalle.is_empty()
                || detalle
                    .iter()
                    .all(|f| f.get("ciego").and_then(Value::as_bool).unwrap_or(false));
            let etiqueta = format!(
                "{} {rol}{}",
                if cursor == seleccion { ">" } else { " " },
                if Some(cursor) == abierta { "-" } else { "+" },
            );
            let (vacio_u, suma_u) = suma_tokens(&detalle, "1h");
            let (vacio_h, suma_h) = suma_tokens(&detalle, "hoy");
            let _ = (vacio_u, vacio_h);
            tabla_filas.push(vec![
                (
                    "rol".to_string(),
                    style::paint(&etiqueta, None, cursor == seleccion, false, mode),
                ),
                (
                    "detalle".to_string(),
                    if ciego {
                        "—".to_string()
                    } else {
                        let mut modelos: Vec<&str> = detalle
                            .iter()
                            .filter_map(|f| f.get("modelo").and_then(Value::as_str))
                            .filter(|s| !s.is_empty())
                            .collect();
                        modelos.sort_unstable();
                        modelos.dedup();
                        let joined = modelos.join(", ");
                        if joined.is_empty() {
                            "—".to_string()
                        } else {
                            short_name(&joined, width)
                        }
                    },
                ),
                (
                    "1h".to_string(),
                    if ciego {
                        "ciego".to_string()
                    } else {
                        format_num(&Value::from(suma_u))
                    },
                ),
                (
                    "hoy".to_string(),
                    if ciego {
                        "ciego".to_string()
                    } else {
                        format_num(&Value::from(suma_h))
                    },
                ),
                (
                    "barra".to_string(),
                    if ciego {
                        String::new()
                    } else {
                        style::bar(Some(suma_h), Some(total_hoy), Some(style::ACCENT), mode, 8)
                    },
                ),
                (
                    "caché %".to_string(),
                    if ciego {
                        "ciego".to_string()
                    } else {
                        detalle
                            .iter()
                            .find(|f| !f.get("ciego").and_then(Value::as_bool).unwrap_or(false))
                            .map(|f| pct_token(&f["hoy"]["cache_pct"]))
                            .unwrap_or_else(|| "ciego".to_string())
                    },
                ),
                ("USD hoy".to_string(), usd_filas(&detalle, "hoy")),
                ("USD mes".to_string(), usd_filas(&detalle, "mes")),
            ]);
            if Some(cursor) == abierta {
                for f in &detalle {
                    tabla_filas.push(vec![
                        (
                            "rol".to_string(),
                            format!(
                                "  {}",
                                short_name(
                                    f.get("buzon").and_then(Value::as_str).unwrap_or_else(|| f
                                        .get("rol")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")),
                                    width.saturating_sub(2),
                                )
                            ),
                        ),
                        (
                            "detalle".to_string(),
                            format!(
                                "{} · {}",
                                f.get("harness").and_then(Value::as_str).unwrap_or("—"),
                                f.get("modelo").and_then(Value::as_str).unwrap_or("—"),
                            ),
                        ),
                        ("1h".to_string(), format_num(&f["1h"]["tokens"])),
                        ("hoy".to_string(), format_num(&f["hoy"]["tokens"])),
                        ("barra".to_string(), String::new()),
                        ("caché %".to_string(), pct_token(&f["hoy"]["cache_pct"])),
                        ("USD hoy".to_string(), usd_filas(&[*f], "hoy")),
                        ("USD mes".to_string(), usd_filas(&[*f], "mes")),
                    ]);
                }
            }
            cursor += 1;
        }
        let ciegos: f64 = filas
            .iter()
            .map(|f| {
                f.get("mes")
                    .and_then(|m| m.get("ciego_tokens"))
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
            })
            .sum();
        let parcial = mes.get("parcial").and_then(Value::as_bool).unwrap_or(false);
        let mes_usd = usd_filas(&todas, "mes");
        tabla_filas.push(vec![
            ("rol".to_string(), "TOTAL".to_string()),
            (
                "detalle".to_string(),
                if ciegos != 0.0 {
                    format!("{} tokens ciegos", format_num(&Value::from(ciegos)))
                } else {
                    String::new()
                },
            ),
            (
                "1h".to_string(),
                if filas.is_empty() {
                    "ciego".to_string()
                } else {
                    format_num(&Value::from(suma_tokens(&todas, "1h").1))
                },
            ),
            (
                "hoy".to_string(),
                if filas.is_empty() {
                    "ciego".to_string()
                } else {
                    format_num(&Value::from(total_hoy))
                },
            ),
            ("barra".to_string(), String::new()),
            ("caché %".to_string(), String::new()),
            ("USD hoy".to_string(), usd_filas(&todas, "hoy")),
            (
                "USD mes".to_string(),
                format!("{mes_usd}{}", if parcial { " (parcial)" } else { "" }),
            ),
        ]);
        lineas.extend(
            style::table(&cols, &tabla_filas, width, " ", mode)
                .into_iter()
                .map(|x| style::cut(&x, width, mode)),
        );
        let anterior = mes.get("anterior").unwrap_or(&Value::Null);
        if !anterior.is_null() && !anterior.as_object().is_none_or(|o| o.is_empty()) {
            let mut texto = format!("  USD mes anterior {}", usd_filas(&todas, "anterior"));
            if anterior
                .get("parcial")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                texto.push_str(" (parcial)");
            }
            lineas.push(style::cut(&texto, width, mode));
        }
    }
    lineas
}
