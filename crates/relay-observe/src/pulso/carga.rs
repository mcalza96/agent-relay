//! Current load, stuck queues and source coverage (RUST-81).
#![forbid(unsafe_code)]

use relay_core::proceso::{duenos, Duenos};

use super::sellos::{epocho, hora_hm};
use super::{num, redondea1};
use serde_json::{json, Value};

/// Label of a `corriendo` row with no recorded owner pid
/// ([`Duenos::SinPid`]): the gate rescue treats it as ownerless, so the
/// panel names it instead of showing it as running. The row stays listed;
/// it is never hidden.
pub const SIN_DUENO: &str = "sin dueño registrado";

fn val_num(v: Option<&Value>) -> Value {
    match v {
        Some(value @ Value::Number(_)) => value.clone(),
        _ => Value::Null,
    }
}

/// Stuck rows: mailboxes, quiet lines and stranded requests.
pub fn atascos(payload: &Value, ahora: f64) -> Value {
    let atasco_min = payload.get("atasco_min").and_then(num).unwrap_or(15.0);
    let quiet_min = payload.get("quiet_min").and_then(num).unwrap_or(30.0);
    let tope_s = payload.get("tope_s").and_then(num).unwrap_or(900.0);
    let mut buzones: Vec<Value> = Vec::new();
    if let Some(obj) = payload.get("buzones_edad").and_then(Value::as_object) {
        let mut pms: Vec<&String> = obj.keys().collect();
        pms.sort();
        for pm in pms {
            let fila = &obj[pm];
            let antigua = fila.get("antigua_min").and_then(num);
            if antigua.is_some_and(|a| a > atasco_min) {
                buzones.push(json!({
                    "buzon": pm,
                    "sin_leer": fila.get("sin_leer").and_then(Value::as_u64).unwrap_or(0),
                    "minutos": Value::from(redondea1(antigua.unwrap_or(0.0))),
                }));
            }
        }
    }
    let mut quietas: Vec<Value> = Vec::new();
    if let Some(obj) = payload.get("lineas_edad").and_then(Value::as_object) {
        let mut lineas: Vec<&String> = obj.keys().collect();
        lineas.sort();
        for linea in lineas {
            if let Some(m) = num(&obj[linea]) {
                if m > quiet_min {
                    quietas.push(json!({"linea": linea, "minutos": Value::from(redondea1(m))}));
                }
            }
        }
    }
    let mut varados: Vec<Value> = Vec::new();
    if let Some(abiertas) = payload.get("abiertas").and_then(Value::as_array) {
        for fila in abiertas {
            let arr = fila.as_array().cloned().unwrap_or_default();
            let (id, recibo, pm, ticket) = (
                arr.first().and_then(Value::as_str).unwrap_or(""),
                arr.get(2).unwrap_or(&Value::Null),
                arr.get(3).and_then(Value::as_str).unwrap_or(""),
                arr.get(4).and_then(Value::as_str).unwrap_or(""),
            );
            if let Some(ts) = epocho(recibo.get("ts").unwrap_or(&Value::Null)) {
                if ahora - ts > tope_s {
                    varados.push(json!({
                        "id": id, "ticket": ticket, "pm": pm,
                        "minutos": Value::from(redondea1((ahora - ts) / 60.0)),
                    }));
                }
            }
        }
    }
    if let Some(pedidos) = payload.get("pedidos").and_then(Value::as_array) {
        for p in pedidos {
            if !matches!(
                p.get("estado").and_then(Value::as_str),
                Some("encolado" | "corriendo")
            ) {
                continue;
            }
            if let Some(ts) = epocho(p.get("encolado_ts").unwrap_or(&Value::Null)) {
                if ahora - ts > tope_s {
                    varados.push(json!({
                        "id": p.get("id"), "ticket": p.get("ticket"),
                        "minutos": Value::from(redondea1((ahora - ts) / 60.0)),
                    }));
                }
            }
        }
    }
    json!({"buzones": buzones, "lineas_quietas": quietas, "pedidos_varados": varados})
}

/// Current load: live devs, suites, queue snapshot.
pub fn carga(payload: &Value, ahora: f64, tz_off: f64) -> Value {
    let pedidos = payload
        .get("pedidos")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut corriendo = 0;
    let mut huerfanos = 0;
    let mut encolados: Vec<&Value> = Vec::new();
    for p in &pedidos {
        match p.get("estado").and_then(Value::as_str) {
            // NR-FILA-SIN-DUENO-UNICA: one owner rule; Muertos counts as
            // orphan, SinPid keeps its own label (see below), only Vivo
            // counts as running.
            Some("corriendo") => match duenos(p) {
                Duenos::Vivo => corriendo += 1,
                Duenos::Muertos => huerfanos += 1,
                Duenos::SinPid => {}
            },
            Some("encolado") => encolados.push(p),
            _ => {}
        }
    }
    let edades: Vec<f64> = encolados
        .iter()
        .filter_map(|p| p.get("encolado_ts").and_then(num))
        .map(|ts| (ahora - ts).max(0.0) / 60.0)
        .collect();
    let mut vivos: Vec<Value> = Vec::new();
    for p in pedidos.iter().filter(|p| {
        matches!(
            p.get("estado").and_then(Value::as_str),
            Some("encolado" | "corriendo")
        ) && !matches!(duenos(p), Duenos::Muertos)
    }) {
        let en_curso = p.get("estado").and_then(Value::as_str) == Some("corriendo");
        // A running row with no recorded owner keeps its row with its own
        // label instead of `corriendo`; it is never hidden.
        let estado = if en_curso && matches!(duenos(p), Duenos::SinPid) {
            Value::from(SIN_DUENO)
        } else {
            p.get("estado").cloned().unwrap_or(Value::Null)
        };
        let ts = if en_curso {
            p.get("inicio_ts")
        } else {
            p.get("encolado_ts")
        };
        vivos.push(json!({
            "id": p.get("id"), "estado": estado, "tipo": p.get("tipo"),
            "ticket": p.get("ticket"), "pr": p.get("pr"),
            "min": ts.and_then(num).map(|t| Value::from(redondea1((ahora - t).max(0.0) / 60.0))).unwrap_or(Value::Null),
        }));
    }
    let gates = json!({
        "corriendo": corriendo,
        "huérfanos": huerfanos,
        "encolados": encolados.len(),
        "ciego": payload.get("gates_ciego").and_then(Value::as_bool).unwrap_or(false),
        "antiguo_min": edades.iter().fold(None::<f64>, |a, b| Some(a.map_or(*b, |x: f64| x.max(*b)))).map(redondea1).map(Value::from).unwrap_or(Value::Null),
        "vivos": vivos,
    });
    match payload.get("carga_ultima") {
        None | Some(Value::Null) => json!({
            "devs": payload.get("devs_vivos").and_then(Value::as_u64).unwrap_or(0),
            "suites": Value::Null, "suites_cola": corriendo, "carga_1m": Value::Null,
            "cubierto": false, "registro": "carga", "gates": gates,
        }),
        Some(ev) => json!({
            "devs": payload.get("devs_vivos").and_then(Value::as_u64).unwrap_or(0),
            "suites": val_num(ev.get("suites")), "suites_cola": corriendo,
            "carga_1m": val_num(ev.get("carga_1m")),
            "hora": ev.get("t").and_then(num).map(|t| hora_hm(t, tz_off)).map(Value::from).unwrap_or(Value::Null),
            "cubierto": true, "registro": Value::Null, "gates": gates,
        }),
    }
}

/// Final coverage report over the drained sources.
pub fn cobertura_final(payload: &Value, hoy: f64) -> Value {
    let mut out = json!({});
    if let Some(obj) = payload.get("cobertura_fuentes").and_then(Value::as_object) {
        let mut fuentes: Vec<&String> = obj.keys().collect();
        fuentes.sort();
        for fuente in fuentes {
            let c = &obj[fuente];
            let ausente = c.get("ausente").and_then(Value::as_bool).unwrap_or(true);
            let desde = c.get("desde").and_then(num);
            let ciego = ausente || desde.is_none();
            let cubre_hoy = !ciego && desde.is_some_and(|d| d <= hoy);
            out[fuente] = json!({
                "desde": desde.map(Value::from).unwrap_or(Value::Null),
                "rotas": c.get("rotas").and_then(Value::as_u64).unwrap_or(0),
                "ausente": ausente,
                "ciego": ciego,
                "cubre_hoy": cubre_hoy,
                "motivo": if ciego {
                    Value::from(format!("falta registro: {fuente}"))
                } else if !cubre_hoy {
                    let d = c.get("desde").map(|v| v.to_string()).unwrap_or_default();
                    Value::from(format!("retención no cubre hoy (desde {d})"))
                } else {
                    Value::Null
                },
                "registro": if ciego || !cubre_hoy { Value::from(fuente.as_str()) } else { Value::Null },
            });
        }
    }
    out
}
