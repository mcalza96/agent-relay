//! Open queue and gate/background reasons over drained inputs (RUST-81).
//!
//! Split from [`super::enriquece`] (400-line file cap): this module owns the
//! open-request rows and the reasons block, both read from the same drained
//! payload as the windows module.
#![forbid(unsafe_code)]

use super::foto::pares;
use super::sellos::epocho;
use super::{num, redondea1, ETAPAS_EN_CURSO};
use serde_json::{json, Value};

/// Gate and background reasons over the photo; none without a queue today.
pub fn razones(payload: &Value, foto: &Value) -> Value {
    let hoy = payload.get("hoy_ts").and_then(num).unwrap_or(0.0);
    let ahora = payload.get("ahora_ts").and_then(num).unwrap_or(0.0);
    let hoy_pedidos: Vec<&Value> = payload
        .get("pedidos")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|p| {
                    epocho(p.get("fin").unwrap_or(&Value::Null))
                        .is_some_and(|f| hoy <= f && f <= ahora)
                })
                .collect()
        })
        .unwrap_or_default();
    if hoy_pedidos.is_empty() {
        return Value::Null;
    }
    let mut out = json!({});
    for v in ["1h", "hoy"] {
        let g = &foto["ventanas"][v]["gate"];
        let (completa, incremental, cache, rojos) = (
            g.get("completa").and_then(Value::as_u64).unwrap_or(0) as f64,
            g.get("incremental").and_then(Value::as_u64).unwrap_or(0) as f64,
            g.get("cache").and_then(Value::as_u64).unwrap_or(0) as f64,
            g.get("rojos").and_then(Value::as_u64).unwrap_or(0) as f64,
        );
        let corr = completa + incremental;
        let ped = corr + cache;
        out[v] = json!({
            "rojas": [rojos, corr, if corr > 0.0 { Value::from((rojos / corr * 100.0).round() as i64) } else { Value::Null }],
            "cache": [cache, ped, if ped > 0.0 { Value::from((cache / ped * 100.0).round() as i64) } else { Value::Null }],
        });
    }
    let largas: Vec<(f64, String)> = hoy_pedidos
        .iter()
        .filter_map(|p| {
            let (fin, ini) = (
                epocho(p.get("fin").unwrap_or(&Value::Null))?,
                epocho(p.get("inicio_ts").unwrap_or(&Value::Null))?,
            );
            Some((
                fin - ini,
                p.get("ticket")
                    .or_else(|| p.get("id"))
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
            ))
        })
        .collect();
    out["larga"] = largas
        .into_iter()
        .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(d, t)| json!([d, t]))
        .unwrap_or(Value::Null);
    let cpu = &foto["ventanas"]["1h"]["fondo"]["cpu"];
    let cubierto = cpu
        .get("cubierto")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let total = cpu.get("total").and_then(num);
    out["cpu"] = match (cubierto, total) {
        (true, Some(t)) => {
            let mayor = cpu
                .get("por_tarea")
                .and_then(Value::as_object)
                .map(|o| {
                    o.iter()
                        .max_by(|a, b| {
                            num(a.1)
                                .partial_cmp(&num(b.1))
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .map(|(k, v)| (k.clone(), num(v).unwrap_or(0.0)))
                })
                .unwrap_or(None);
            match mayor {
                Some((k, v)) => json!([
                    (t / 36000.0).round() as i64,
                    k,
                    (v / t * 100.0).round() as i64
                ]),
                None => Value::Null,
            }
        }
        _ => Value::Null,
    };
    out
}

/// One row per open request, in urgency order; no stamp means `—`.
pub fn en_curso(payload: &Value) -> Value {
    let ahora = payload.get("ahora_ts").and_then(num).unwrap_or(0.0);
    let mut filas: Vec<Value> = Vec::new();
    let mut claves: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut alta = |ticket: Option<Value>,
                    pr: Option<Value>,
                    pm: Option<Value>,
                    fase: &str,
                    sello: Option<f64>,
                    nota: Option<Value>,
                    minutos: Option<f64>| {
        let clave = match (&ticket, &pr) {
            (Some(t), _) if !t.is_null() => format!("ticket:{t}"),
            (_, Some(p)) if !p.is_null() => format!("pr:{p}"),
            _ => format!("fila:{}", filas.len()),
        };
        if !claves.insert(clave) {
            return;
        }
        let minutos = match (minutos, sello) {
            (Some(m), _) => Value::from(m),
            (None, Some(t)) => Value::from(redondea1(((ahora - t) / 60.0).max(0.0))),
            (None, None) => Value::from("—"),
        };
        filas.push(json!({
            "ticket": ticket.unwrap_or(Value::Null),
            "pr": pr.unwrap_or(Value::Null),
            "pm": pm.unwrap_or(Value::Null),
            "etapa": fase,
            "minutos": minutos,
            "nota": nota.unwrap_or(Value::Null),
        }));
    };
    let abiertas: Vec<Value> = payload
        .get("abiertas")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let pedidos: Vec<Value> = payload
        .get("pedidos")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut por_pr: std::collections::HashMap<String, (Option<Value>, Option<Value>)> =
        std::collections::HashMap::new();
    for fila in &abiertas {
        let (recibo, pm, ticket) = (
            fila.get(2).unwrap_or(&Value::Null),
            fila.get(3).cloned(),
            fila.get(4).cloned(),
        );
        if let Some(pr) = recibo.get("pr") {
            if !pr.is_null() {
                por_pr.insert(pr.to_string(), (ticket, pm));
            }
        }
    }
    let mut errores: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
    for p in &pedidos {
        if p.get("tipo").and_then(Value::as_str) != Some("registro") {
            continue;
        }
        let Some(pr) = p.get("pr") else { continue };
        if pr.is_null() {
            continue;
        }
        if !matches!(
            p.get("estado").and_then(Value::as_str),
            Some("error" | "rojo" | "rojo-base" | "tope")
        ) {
            continue;
        }
        let anterior = errores.get(&pr.to_string());
        let mas_nuevo = match anterior {
            None => true,
            Some(a) => {
                num(p.get("encolado_ts").unwrap_or(&Value::Null)).unwrap_or(0.0)
                    >= num(a.get("encolado_ts").unwrap_or(&Value::Null)).unwrap_or(0.0)
            }
        };
        if mas_nuevo {
            errores.insert(pr.to_string(), p.clone());
        }
    }
    for (pr_s, p) in &errores {
        let (ticket, pm) = por_pr
            .get(pr_s)
            .cloned()
            .unwrap_or((p.get("ticket").cloned(), p.get("quien").cloned()));
        let detalle = p
            .get("detalle")
            .cloned()
            .or_else(|| p.get("motivo").cloned());
        alta(
            ticket,
            Some(p.get("pr").cloned().unwrap_or(Value::Null)),
            pm,
            "devuelta",
            epocho(p.get("fin").unwrap_or(&Value::Null))
                .or_else(|| epocho(p.get("encolado_ts").unwrap_or(&Value::Null))),
            detalle,
            None,
        );
    }
    for p in &pedidos {
        match p.get("estado").and_then(Value::as_str) {
            Some("encolado") => alta(
                p.get("ticket").cloned(),
                p.get("pr").cloned(),
                p.get("quien").cloned(),
                "gate cola",
                epocho(p.get("encolado_ts").unwrap_or(&Value::Null)),
                p.get("tipo").cloned(),
                None,
            ),
            Some("corriendo") => alta(
                p.get("ticket").cloned(),
                p.get("pr").cloned(),
                p.get("quien").cloned(),
                "gate corre",
                epocho(p.get("inicio_ts").unwrap_or(&Value::Null))
                    .or_else(|| epocho(p.get("inicio").unwrap_or(&Value::Null))),
                p.get("tipo").cloned(),
                None,
            ),
            _ => {}
        }
    }
    let lanzamientos = payload
        .get("lanzamientos")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut aprob_por_pr: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    for (t, ev) in pares(payload, "aprobaciones") {
        if let Some(pr) = ev.get("pr").map(|v| v.to_string()) {
            aprob_por_pr
                .entry(pr)
                .and_modify(|v| *v = v.max(t))
                .or_insert(t);
        }
    }
    for fila in &abiertas {
        let (id, recibo, pm, ticket) = (
            fila.get(0).and_then(Value::as_str).unwrap_or(""),
            fila.get(2).unwrap_or(&Value::Null),
            fila.get(3).cloned(),
            fila.get(4).cloned(),
        );
        let pr = recibo.get("pr").cloned().unwrap_or(Value::Null);
        if !pr.is_null() && errores.contains_key(&pr.to_string()) {
            continue;
        }
        if !pr.is_null() {
            let lanz = lanzamientos.get(id).unwrap_or(&Value::Null);
            let sello = epocho(lanz.get("ts").unwrap_or(&Value::Null))
                .or_else(|| epocho(lanz.get("created").unwrap_or(&Value::Null)))
                .or_else(|| epocho(recibo.get("fecha").unwrap_or(&Value::Null)));
            let sello = match aprob_por_pr.get(&pr.to_string()) {
                Some(t) => Some(sello.map_or(*t, |s| s.max(*t))),
                None => sello,
            };
            alta(ticket, Some(pr), pm, "revisión", sello, None, None);
        } else {
            let lanz = lanzamientos.get(id).unwrap_or(&Value::Null);
            let sello = epocho(lanz.get("ts").unwrap_or(&Value::Null))
                .or_else(|| epocho(lanz.get("created").unwrap_or(&Value::Null)))
                .or_else(|| epocho(recibo.get("fecha").unwrap_or(&Value::Null)));
            alta(ticket, None, pm, "dev", sello, None, None);
        }
    }
    for (t, ev) in pares(payload, "aprobaciones") {
        if matches!(ev.get("pr"), Some(pr) if !pr.is_null()) {
            alta(
                None,
                ev.get("pr").cloned(),
                ev.get("por").cloned(),
                "revisión",
                Some(t),
                None,
                None,
            );
        }
    }
    for datos in payload
        .get("por_lanzar")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        alta(
            datos.get("ticket").cloned(),
            None,
            datos.get("pm").cloned(),
            "por lanzar",
            epocho(datos.get("created").unwrap_or(&Value::Null))
                .or_else(|| epocho(datos.get("ts").unwrap_or(&Value::Null))),
            None,
            None,
        );
    }
    let atasc = super::carga::atascos(payload, ahora);
    for b in atasc
        .get("buzones")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        alta(
            None,
            None,
            b.get("buzon").cloned(),
            "buzón",
            None,
            b.get("sin_leer")
                .map(|n| Value::from(format!("{n} sin leer"))),
            b.get("minutos").and_then(num),
        );
    }
    for q in atasc
        .get("lineas_quietas")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        alta(
            None,
            None,
            q.get("linea").cloned(),
            "línea",
            None,
            None,
            q.get("minutos").and_then(num),
        );
    }
    let orden: std::collections::HashMap<&str, usize> = ETAPAS_EN_CURSO
        .iter()
        .enumerate()
        .map(|(i, e)| (*e, i))
        .collect();
    let mut filas2 = filas;
    filas2.sort_by(|a, b| {
        let oa = a
            .get("etapa")
            .and_then(Value::as_str)
            .map(|e| orden.get(e).copied().unwrap_or(99))
            .unwrap_or(99);
        let ob = b
            .get("etapa")
            .and_then(Value::as_str)
            .map(|e| orden.get(e).copied().unwrap_or(99))
            .unwrap_or(99);
        oa.cmp(&ob).then(
            num(b.get("minutos").unwrap_or(&Value::Null))
                .unwrap_or(-1.0)
                .partial_cmp(&num(a.get("minutos").unwrap_or(&Value::Null)).unwrap_or(-1.0))
                .unwrap_or(std::cmp::Ordering::Equal),
        )
    });
    Value::from(filas2)
}
