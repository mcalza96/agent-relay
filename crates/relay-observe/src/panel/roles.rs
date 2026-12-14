//! Global view: compact role rows.
#![forbid(unsafe_code)]

use super::format::{format_num, pct_token, short_name};
use crate::style::{self, Column, Mode};
use serde_json::Value;

/// Default role group name for the owner mailbox.
pub const OWNER_GROUP: &str = "PO";

/// A token count in one window, `None` without activity there (or without
/// the window at all in hand-built fixtures).
fn tokens_num(f: &Value, ventana: &str) -> Option<f64> {
    f.get(ventana)?.get("tokens")?.as_f64()
}

/// A row carries data when any window holds a token count. Short-window
/// silence never hides month data: a project billing the month but quiet
/// today still shows its rows (its quiet cells read `0`, not `ciego`).
fn tiene_datos(f: &Value) -> bool {
    ["1h", "hoy", "mes", "anterior"]
        .iter()
        .any(|v| tokens_num(f, v).is_some())
}

/// A row without data in any window: the source never delivered, or the
/// bridge could not read it (the reason travels in the row's `razon`).
fn es_ciega(f: &Value) -> bool {
    !tiene_datos(f)
}

/// A known USD cost in one window, `None` without tariff or without data.
fn costo_conocido(f: &Value, ventana: &str) -> Option<f64> {
    f.get(ventana)?.get("costo_usd")?.as_f64()
}

/// USD cell: the known sum; `sin tarifa: <models>` with tokens but no
/// price (named so their tariff can be added, never an anonymous figure);
/// `sin tarifa` when no model is attributable; `ciego` without a readable
/// row; `—` without activity in the window.
fn celda_usd(filas: &[&Value], ventana: &str) -> String {
    if filas.is_empty() || filas.iter().all(|f| es_ciega(f)) {
        return "ciego".to_string();
    }
    let mut total = 0.0;
    let mut alguno = false;
    for f in filas {
        if let Some(c) = costo_conocido(f, ventana) {
            total += c;
            alguno = true;
        }
    }
    if alguno {
        return format!("${}", format_num(&Value::from(total)));
    }
    let models = models_without_tariff(filas, ventana);
    if models.is_empty() {
        if filas.iter().any(|f| tokens_num(f, ventana).is_some()) {
            return "sin tarifa".to_string();
        }
        return "—".to_string();
    }
    format!("sin tarifa: {}", models.join(", "))
}

/// Sorted distinct models of rows with usage but no known cost in
/// `ventana`: tariff-less, always named, never an anonymous token count.
/// Rows without a model carry `modelo` null and never list here.
fn models_without_tariff(filas: &[&Value], ventana: &str) -> Vec<String> {
    let mut models: Vec<String> = filas
        .iter()
        .filter(|f| tokens_num(f, ventana).is_some() && costo_conocido(f, ventana).is_none())
        .filter_map(|f| f.get("modelo").and_then(Value::as_str))
        .filter(|m| !m.is_empty() && *m != "<synthetic>" && *m != "None")
        .map(str::to_string)
        .collect();
    models.sort();
    models.dedup();
    models
}

/// `(parcial: …)` names how many total rows are blind or tariff-less;
/// anywhere else the total stands as complete.
fn parcial(n_ciegas: usize, n_sin: usize) -> String {
    let mut partes = Vec::new();
    if n_ciegas > 0 {
        partes.push(format!(
            "{n_ciegas} {}",
            if n_ciegas == 1 { "ciega" } else { "ciegas" }
        ));
    }
    if n_sin > 0 {
        partes.push(format!("{n_sin} sin tarifa"));
    }
    if partes.is_empty() {
        String::new()
    } else {
        format!(" (parcial: {})", partes.join(", "))
    }
}

fn suma_tokens(filas: &[&Value], ventana: &str) -> (bool, f64) {
    let mut total = 0.0;
    let mut datos = false;
    for f in filas {
        if tiene_datos(f) {
            datos = true;
        }
        total += tokens_num(f, ventana).unwrap_or(0.0);
    }
    (!datos, total)
}

/// A project without token data has no row with data in any window (or no
/// rows at all); a paused project billing the month still draws its table.
fn sin_datos(filas: &[&Value]) -> bool {
    filas.iter().all(|f| es_ciega(f))
}

pub fn block_roles(foto: &Value, width: usize, mode: Option<Mode>) -> Vec<String> {
    let cols = [
        Column {
            key: "rol",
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
        Column {
            key: "detalle",
            width: 22,
            right: false,
        },
    ];
    let mes = foto.get("mes").unwrap_or(&Value::Null);
    let mut lineas = vec![
        String::new(),
        style::paint("ROLES", Some(style::ACCENT), true, false, mode),
    ];
    let roles = foto
        .get("roles")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for proyecto in &roles {
        let nombre = proyecto.get("nombre").and_then(Value::as_str).unwrap_or("");
        let filas: Vec<&Value> = proyecto
            .get("filas")
            .and_then(Value::as_array)
            .map(|a| a.iter().collect())
            .unwrap_or_default();
        if sin_datos(&filas) {
            lineas.push(style::cut(&format!("{nombre}  no token data"), width, mode));
            continue;
        }
        lineas.push(style::paint(nombre, Some(style::ACCENT), true, false, mode));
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
            let ciego = detalle.is_empty() || detalle.iter().all(|f| es_ciega(f));
            let etiqueta = format!("  {rol}+",);
            let (_, suma_u) = suma_tokens(&detalle, "1h");
            let (_, suma_h) = suma_tokens(&detalle, "hoy");
            tabla_filas.push(vec![
                ("rol".to_string(), etiqueta),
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
                            .find(|f| tiene_datos(f))
                            .map(|f| pct_token(&f["hoy"]["cache_pct"]))
                            .unwrap_or_else(|| "—".to_string())
                    },
                ),
                ("USD hoy".to_string(), celda_usd(&detalle, "hoy")),
                ("USD mes".to_string(), celda_usd(&detalle, "mes")),
                (
                    "detalle".to_string(),
                    if ciego {
                        "—".to_string()
                    } else {
                        let mut modelos: Vec<&str> = detalle
                            .iter()
                            .filter(|f| tiene_datos(f))
                            .filter_map(|f| f.get("modelo").and_then(Value::as_str))
                            // `<synthetic>` is a sampler mark, not a model:
                            // it never names the detail. Model-less rows
                            // carry null and show as untagged.
                            .filter(|s| !s.is_empty() && *s != "<synthetic>" && *s != "None")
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
            ]);
        }
        let sin_mes = models_without_tariff(&todas, "mes");
        let parcial_mes = {
            let n_ciegas = filas.iter().filter(|f| es_ciega(f)).count();
            let n_sin = filas
                .iter()
                .filter(|f| tokens_num(f, "mes").is_some() && costo_conocido(f, "mes").is_none())
                .count();
            parcial(n_ciegas, n_sin)
        };
        let parcial_anterior = {
            let n_ciegas = filas.iter().filter(|f| es_ciega(f)).count();
            let n_sin = filas
                .iter()
                .filter(|f| {
                    tokens_num(f, "anterior").is_some() && costo_conocido(f, "anterior").is_none()
                })
                .count();
            parcial(n_ciegas, n_sin)
        };
        let mes_usd = celda_usd(&todas, "mes");
        tabla_filas.push(vec![
            ("rol".to_string(), "TOTAL".to_string()),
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
            ("USD hoy".to_string(), celda_usd(&todas, "hoy")),
            ("USD mes".to_string(), format!("{mes_usd}{parcial_mes}")),
            (
                "detalle".to_string(),
                if sin_mes.is_empty() {
                    String::new()
                } else {
                    // No anonymous blind figure: the models without tariff
                    // are named so their tariff can be added.
                    format!("sin tarifa: {}", sin_mes.join(", "))
                },
            ),
        ]);
        lineas.extend(
            style::table(&cols, &tabla_filas, width, " ", mode)
                .into_iter()
                .map(|x| style::cut(&x, width, mode)),
        );
        let anterior = mes.get("anterior").unwrap_or(&Value::Null);
        if !anterior.is_null() && !anterior.as_object().is_none_or(|o| o.is_empty()) {
            let texto = format!(
                "  USD mes anterior {}{parcial_anterior}",
                celda_usd(&todas, "anterior")
            );
            lineas.push(style::cut(&texto, width, mode));
        }
    }
    lineas
}
