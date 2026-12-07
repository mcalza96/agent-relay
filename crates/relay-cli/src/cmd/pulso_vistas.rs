//! `relay pulso` shared views (RUST-81): health, role status and helpers.
//!
//! Gathering stays in the `pulse.py` bridge; this module only renders the
//! already drained payload so `cmd/pulso.rs` stays under the 400-line cap.
#![forbid(unsafe_code)]

use serde_json::Value;

/// Absolute-path redaction shared with the old role-status view.
fn sin_rutas(linea: &str, conocidas: &[String]) -> String {
    let mut salida = linea.to_string();
    let mut rutas: Vec<&String> = conocidas.iter().collect();
    rutas.sort_by_key(|a| std::cmp::Reverse(a.len()));
    for ruta in rutas {
        if !ruta.is_empty() {
            salida = salida.replace(ruta.as_str(), "<ruta>");
        }
    }
    let mut fuera = String::with_capacity(salida.len());
    let bytes = salida.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let resto = &salida[i..];
        let es_abs = resto.starts_with("/Users/")
            || resto.starts_with("/private/")
            || resto.starts_with("/tmp/")
            || resto.starts_with("/var/")
            || resto.starts_with("/home/");
        if es_abs {
            while i < bytes.len()
                && !matches!(bytes[i], b' ' | b',' | b';' | b':' | b')' | b'"' | b'\'')
            {
                i += 1;
            }
            fuera.push_str("<ruta>");
        } else {
            fuera.push(bytes[i] as char);
            i += 1;
        }
    }
    fuera
}

fn recorta(lineas: Vec<String>) -> Vec<String> {
    const TOPE: usize = 40;
    if lineas.len() <= TOPE {
        return lineas;
    }
    let faltan = lineas.len() - (TOPE - 1);
    let mut salida: Vec<String> = lineas.into_iter().take(TOPE - 1).collect();
    salida.push(format!(
        "... y {faltan} líneas más fuera del tope de {TOPE}"
    ));
    salida
}

/// Health line over already drained queue, sweep, quota and launch counts.
pub fn salud(payload: &Value) -> String {
    let corriendo = payload
        .get("gates_corriendo")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let espera = payload
        .get("gates_espera")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let fondo = match payload.get("fondo_min").and_then(Value::as_f64) {
        Some(m) => format!("hace {m:.0} min"),
        None => "sin pasada".to_string(),
    };
    let vivos = payload.get("vivos").and_then(Value::as_u64).unwrap_or(0);
    let cupo = payload.get("cupo").and_then(Value::as_u64).unwrap_or(0);
    let lanzables = payload
        .get("lanzables")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    format!(
        "salud: gates {corriendo} corriendo {espera} en espera; fondo {fondo}; cupo {vivos}/{cupo}; lanzables {lanzables}"
    )
}

/// Next-interval factor: doubled while the pulse itself is over budget.
pub fn tope(foto_v: &Value) -> u64 {
    let excedido = foto_v
        .get("relojes")
        .and_then(Value::as_array)
        .map(|rs| {
            rs.iter()
                .any(|r| r.get("excedido").and_then(Value::as_bool).unwrap_or(false))
        })
        .unwrap_or(false);
    if excedido {
        2
    } else {
        1
    }
}

/// Role-status lines over drained signatures, decisions and authorizations.
pub fn estado(payload: &Value) -> String {
    let conocidas: Vec<String> = ["root", "gestion"]
        .iter()
        .filter_map(|k| payload.get(k).and_then(Value::as_str).map(str::to_string))
        .collect();
    let mut lineas: Vec<String> = vec![
        payload
            .get("salud")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        String::new(),
    ];
    let rol = payload.get("rol").and_then(Value::as_str).unwrap_or("");
    if rol == "pm" {
        for l in payload
            .get("pm")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            lineas.push(l.as_str().unwrap_or("").to_string());
        }
    } else {
        lineas.push("Firmas pendientes:".to_string());
        let firmas: Vec<String> = payload
            .get("firmas")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter(|f| {
                        !f.get("mergeada").and_then(Value::as_bool).unwrap_or(false)
                            && f.get("exigido").and_then(Value::as_bool).unwrap_or(false)
                            && !f.get("firmado").and_then(Value::as_bool).unwrap_or(false)
                    })
                    .map(|f| {
                        format!(
                            "firma: PR #{} {} {} {} {:.0} min",
                            f.get("pr").map(|v| v.to_string()).unwrap_or_default(),
                            f.get("head").and_then(Value::as_str).unwrap_or(""),
                            f.get("ticket").and_then(Value::as_str).unwrap_or(""),
                            f.get("resumen").and_then(Value::as_str).unwrap_or(""),
                            f.get("minutos").and_then(Value::as_f64).unwrap_or(0.0),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        lineas.extend(if firmas.is_empty() {
            vec!["firmas: ninguna".to_string()]
        } else {
            firmas
        });
        lineas.extend([
            String::new(),
            "Autorizaciones y decisiones pendientes:".to_string(),
        ]);
        let decisiones: Vec<String> = payload
            .get("decisiones")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|d| {
                        format!(
                            "decision: {} {} {}: {}",
                            d.get("pm").and_then(Value::as_str).unwrap_or(""),
                            d.get("id").and_then(Value::as_str).unwrap_or(""),
                            d.get("cuando").and_then(Value::as_str).unwrap_or("?"),
                            d.get("texto")
                                .and_then(Value::as_str)
                                .unwrap_or("(sin texto)"),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        lineas.extend(if decisiones.is_empty() {
            vec!["decisiones: ninguna".to_string()]
        } else {
            decisiones
        });
        lineas.extend([String::new(), "Autorizaciones pendientes:".to_string()]);
        let autorizaciones: Vec<String> = payload
            .get("autorizaciones")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|x| {
                        format!(
                            "autorizacion: {} {} {} ticket={} head={} PM={} en {}",
                            x.get("tipo").and_then(Value::as_str).unwrap_or(""),
                            x.get("id").and_then(Value::as_str).unwrap_or(""),
                            x.get("cuando").and_then(Value::as_str).unwrap_or("?"),
                            x.get("ticket").and_then(Value::as_str).unwrap_or(""),
                            x.get("head").and_then(Value::as_str).unwrap_or(""),
                            x.get("pm").and_then(Value::as_str).unwrap_or(""),
                            x.get("buzon").and_then(Value::as_str).unwrap_or(""),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        lineas.extend(if autorizaciones.is_empty() {
            vec!["autorizaciones: ninguna".to_string()]
        } else {
            autorizaciones
        });
    }
    recorta(lineas)
        .iter()
        .map(|l| sin_rutas(l, &conocidas))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}
