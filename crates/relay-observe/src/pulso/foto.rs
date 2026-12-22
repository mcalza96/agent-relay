//! Window aggregation, clocks, load and photo assembly (RUST-81).
//!
//! Pure derivation over the drained payload the bridge gathers; see
//! [`foto`] for the payload schema.
#![forbid(unsafe_code)]

use super::sellos::merges_de_lineas;
use super::{
    causa_devolucion, clase_gate, countable_model, dia_de, es_corrida_gate, es_entrega, es_infra,
    es_rojo_real, mediana_val, num, p90_val, redondea3, CAUSAS,
};
use serde_json::{json, Value};

/// Borrowed `(time, event)` pairs over one drained array in the payload.
///
/// Returns references into `payload`, never clones: one panel refresh used
/// to duplicate ~25 MB of `Value`s per project through this helper.
pub fn pares<'a>(payload: &'a Value, clave: &str) -> Vec<(f64, &'a Value)> {
    static NULO: Value = Value::Null;
    payload
        .get(clave)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|par| {
                    let t = num(par.get(0)?)?;
                    Some((t, par.get(1).unwrap_or(&NULO)))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn en_ventana<'a>(evs: &[(f64, &'a Value)], desde: f64, hasta: f64) -> Vec<(f64, &'a Value)> {
    evs.iter()
        .filter(|(t, _)| desde <= *t && *t <= hasta)
        .map(|(t, e)| (*t, *e))
        .collect()
}

struct Deriva {
    devol: std::collections::HashMap<String, Vec<f64>>,
    primera: Vec<(f64, bool)>,
}

fn derivar(
    gates: &[(f64, &Value)],
    abiertas: &[Vec<Value>],
    tz_off: f64,
    ventana_s: f64,
) -> Deriva {
    let mut superseded: Vec<String> = Vec::new();
    for fila in abiertas {
        let recibo = fila.get(2).unwrap_or(&Value::Null);
        if recibo.get("status").and_then(Value::as_str) == Some("superseded") {
            if let Some(id) = fila.first().and_then(Value::as_str) {
                superseded.push(id.to_string());
            }
        }
    }
    let rojos: Vec<(f64, String, Vec<String>)> = gates
        .iter()
        .filter(|(_, ev)| es_entrega(ev) && es_rojo_real(ev))
        .map(|(t, ev)| {
            (
                *t,
                ev.get("ticket")
                    .or_else(|| ev.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                super::tests_fallidos(ev),
            )
        })
        .collect();
    let mut vistos: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut devol: std::collections::HashMap<String, Vec<f64>> = std::collections::HashMap::new();
    for (t, ev) in gates {
        let Some(causa) = causa_devolucion(ev, &superseded, &rojos, *t, ventana_s) else {
            continue;
        };
        let ticket = ev
            .get("ticket")
            .or_else(|| ev.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let sello = match ev.get("sha").and_then(Value::as_str) {
            Some(sha) if !sha.is_empty() => format!("sha:{sha}"),
            _ => format!("dia:{}", dia_de(*t, tz_off)),
        };
        let clave = format!("{ticket}|{sello}|{causa}");
        if !vistos.insert(clave) {
            continue;
        }
        devol.entry(causa.to_string()).or_default().push(*t);
        if causa != super::CAUSA_INFRA {
            devol.entry("total".to_string()).or_default().push(*t);
        }
    }
    let mut entregas: Vec<(f64, &Value)> = gates
        .iter()
        .filter(|(_, ev)| es_entrega(ev))
        .map(|(t, ev)| (*t, *ev))
        .collect();
    entregas.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut primera: Vec<(f64, bool)> = Vec::new();
    let mut vistos_pedidos: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (t, ev) in entregas {
        let pedido = ev
            .get("ticket")
            .or_else(|| ev.get("id"))
            .or_else(|| ev.get("sha"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if pedido.is_empty() {
            continue;
        }
        if es_rojo_real(ev) && es_infra(ev, t, ventana_s, &rojos) {
            continue;
        }
        if !vistos_pedidos.insert(pedido.to_string()) {
            continue;
        }
        let paso = ev
            .get("resultado")
            .and_then(Value::as_str)
            .is_some_and(relay_core::resultado_gate::es_resultado_verde);
        primera.push((t, paso));
    }
    Deriva { devol, primera }
}

fn merges_ventana(payload: &Value, gates: &[(f64, &Value)], desde: f64, hasta: f64) -> usize {
    match payload.get("git_log").and_then(Value::as_array) {
        Some(lineas) => {
            let textos: Vec<&str> = lineas.iter().filter_map(Value::as_str).collect();
            merges_de_lineas(&textos, desde, hasta).len()
        }
        None => {
            let mut vistos: std::collections::HashSet<String> = std::collections::HashSet::new();
            for (t, ev) in gates {
                if !(desde <= *t && *t <= hasta) {
                    continue;
                }
                if ev.get("etapa").and_then(Value::as_str) != Some("mergear-total") {
                    continue;
                }
                if ev.get("resultado").and_then(Value::as_str) != Some("ok") {
                    continue;
                }
                vistos.insert(format!(
                    "{}|{}|{}",
                    ev.get("ticket").map(|v| v.to_string()).unwrap_or_default(),
                    ev.get("pr").map(|v| v.to_string()).unwrap_or_default(),
                    ev.get("inicio").map(|v| v.to_string()).unwrap_or_default()
                ));
            }
            vistos.len()
        }
    }
}

fn ventana(
    payload: &Value,
    gates: &[(f64, &Value)],
    deriva: &Deriva,
    desde: f64,
    hasta: f64,
    tz_off: f64,
) -> Value {
    let _ = tz_off;
    // Borrowed once: this key fed four separate clones per window before.
    let metricas = pares(payload, "metricas_dev");
    let en: Vec<(f64, &Value)> = en_ventana(gates, desde, hasta);
    let corridas: Vec<(f64, &Value)> = en
        .iter()
        .filter(|(_, ev)| es_corrida_gate(ev))
        .map(|(t, e)| (*t, *e))
        .collect();
    let entregas = en.iter().filter(|(_, ev)| es_entrega(ev)).count();
    let en_causa = |causa: &str| {
        deriva
            .devol
            .get(causa)
            .map(|v| v.iter().filter(|t| desde <= **t && **t <= hasta).count())
            .unwrap_or(0)
    };
    let primera: Vec<bool> = deriva
        .primera
        .iter()
        .filter(|(t, _)| desde <= *t && *t <= hasta)
        .map(|(_, ok)| *ok)
        .collect();
    let (n_ok, n_primera) = (primera.iter().filter(|o| **o).count(), primera.len());
    let espera: Vec<&Value> = corridas
        .iter()
        .filter_map(|(_, ev)| ev.get("espera_s"))
        .filter(|v| num(v).is_some())
        .collect();
    let duracion: Vec<&Value> = corridas
        .iter()
        .filter_map(|(_, ev)| ev.get("duracion_s"))
        .filter(|v| num(v).is_some())
        .collect();
    let mut arboles: std::collections::HashMap<String, (bool, bool)> =
        std::collections::HashMap::new();
    for (_, ev) in &corridas {
        let arbol = ev.get("tree").map(|v| v.to_string()).unwrap_or_default();
        let d = arboles.entry(arbol).or_insert((false, false));
        d.0 = d.0 || es_rojo_real(ev);
        d.1 = d.1 || ev.get("resultado").and_then(Value::as_str) == Some("ok");
    }
    let flaky = arboles.values().filter(|(r, v)| *r && *v).count();
    let clase = |c: &str| {
        corridas
            .iter()
            .filter(|(_, ev)| clase_gate(ev) == c)
            .count()
    };
    let por_modelo = {
        let mut modelos: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        for (_, ev) in en_ventana(&metricas, desde, hasta) {
            if let Some(m) = ev.get("modelo").and_then(Value::as_str) {
                if countable_model(Some(m)) && !m.is_empty() {
                    *modelos.entry(m.to_string()).or_default() += 1;
                }
            }
        }
        let mut m: Value = json!({});
        let mut claves: Vec<String> = modelos.keys().cloned().collect();
        claves.sort();
        for k in claves {
            m[k] = json!(modelos[&k]);
        }
        m
    };
    let despertares: Vec<(f64, String)> = pares(payload, "wakes")
        .into_iter()
        .filter(|(t, _)| desde <= *t && *t <= hasta)
        .filter_map(|(t, v)| Some((t, v.get(1)?.as_str()?.to_string())))
        .collect();
    let ticks: usize = payload
        .get("ticks")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(num)
                .filter(|t| desde <= *t && *t <= hasta)
                .count()
        })
        .unwrap_or(0);
    let mut cpu: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    for (_, ev) in en_ventana(&pares(payload, "costo"), desde, hasta) {
        let tarea = ev.get("tarea").and_then(Value::as_str).unwrap_or("?");
        if let Some(c) = ev.get("cpu_ms").and_then(num) {
            *cpu.entry(format!("cpu:{tarea}")).or_default() += c;
        }
    }
    let cubre = |fuente: &str| {
        let cob = payload.get("cobertura_fuentes").and_then(|c| c.get(fuente));
        let ciego = cob
            .map(|c| {
                c.get("ausente").and_then(Value::as_bool).unwrap_or(true)
                    || c.get("desde").and_then(num).is_none()
            })
            .unwrap_or(true);
        let desde_cob = cob.and_then(|c| c.get("desde")).and_then(num);
        !ciego && desde_cob.is_some_and(|d| d <= desde)
    };
    let cubre_cpu = cubre("costo-fondo");
    let cubre_wakes = cubre("wakes");
    let cubre_ticks = cubre("ticks");
    let cpu_total = cpu.values().sum::<f64>();
    let mut por_tarea = json!({});
    let mut tareas: Vec<String> = cpu.keys().cloned().collect();
    tareas.sort();
    for k in tareas {
        por_tarea[k.clone()] = Value::from(redondea3(cpu[&k]));
    }
    let mut por_causa = serde_json::Map::new();
    for causa in CAUSAS {
        por_causa.insert((*causa).to_string(), Value::from(en_causa(causa)));
    }
    let devol_total = deriva
        .devol
        .get("total")
        .map(|v| v.iter().filter(|t| desde <= **t && **t <= hasta).count())
        .unwrap_or(0);
    json!({
        "flujo": {
            "entregas": entregas,
            "merges": merges_ventana(payload, gates, desde, hasta),
            "devoluciones": {
                "total": devol_total,
                "por_causa": por_causa,
            },
            "primera_pasada": {
                "n": n_primera,
                "ok": n_ok,
                "tasa": if n_primera > 0 { Value::from(redondea3(n_ok as f64 / n_primera as f64)) } else { Value::Null },
            },
        },
        "gate": {
            "espera": {"p50": mediana_val(&espera), "p90": p90_val(&espera)},
            "duracion": {"p50": mediana_val(&duracion), "p90": p90_val(&duracion)},
            "rojos": corridas.iter().filter(|(_, ev)| es_rojo_real(ev)).count(),
            "flaky": flaky,
            "incremental": clase("incremental"),
            "completa": clase("completa"),
            "cache": clase("cache"),
        },
        "fondo": {
            "despertares": {
                "total": if cubre_wakes { Value::from(despertares.len()) } else { Value::Null },
                "por_buzon": if cubre_wakes {
                    let mut cuenta: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
                    for (_, b) in &despertares { *cuenta.entry(b.clone()).or_default() += 1; }
                    let mut o = json!({});
                    let mut ks: Vec<String> = cuenta.keys().cloned().collect();
                    ks.sort();
                    for k in ks { o[k.clone()] = json!(cuenta[&k]); }
                    o
                } else { json!({}) },
                "cubierto": cubre_wakes,
                "registro": if cubre_wakes { Value::Null } else { Value::from("wakes") },
            },
            "ticks_omitidos": {
                "total": if cubre_ticks { Value::from(ticks) } else { Value::Null },
                "cubierto": cubre_ticks,
                "registro": if cubre_ticks { Value::Null } else { Value::from("ticks") },
            },
            "cpu": {
                "total": if cubre_cpu { Value::from(redondea3(cpu_total)) } else { Value::Null },
                "por_tarea": if cubre_cpu { por_tarea } else { json!({}) },
                "cubierto": cubre_cpu,
                "registro": if cubre_cpu { Value::Null } else { Value::from("costo-fondo") },
            },
        },
        "devs": {
            "sesiones": en_ventana(&metricas, desde, hasta).len(),
            "duracion": {
                "p50": mediana_val(&en_ventana(&metricas, desde, hasta).iter().filter_map(|(_, ev)| ev.get("duracion_s")).filter(|v| num(v).is_some()).collect::<Vec<_>>()),
                "p90": p90_val(&en_ventana(&metricas, desde, hasta).iter().filter_map(|(_, ev)| ev.get("duracion_s")).filter(|v| num(v).is_some()).collect::<Vec<_>>()),
            },
            "modelos": por_modelo,
        },
    })
}

/// Full pulse photo over one drained payload (mirrors `Pulso.foto`).
pub fn foto(payload: &Value) -> Value {
    let ahora = payload.get("ahora_ts").and_then(num).unwrap_or(0.0);
    let hoy = payload.get("hoy_ts").and_then(num).unwrap_or(0.0);
    let una_h = payload.get("un_hora_ts").and_then(num).unwrap_or(0.0);
    let tz = payload.get("tz_offset_s").and_then(num).unwrap_or(0.0);
    let ventana_s = payload
        .get("ventana_infra_s")
        .and_then(num)
        .unwrap_or(1800.0);
    let gates = pares(payload, "gates");
    let abiertas: Vec<Vec<Value>> = payload
        .get("abiertas")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|f| f.as_array().cloned().unwrap_or_default())
                .collect()
        })
        .unwrap_or_default();
    let deriva = derivar(&gates, &abiertas, tz, ventana_s);
    let v1h = ventana(payload, &gates, &deriva, una_h, ahora, tz);
    let vhoy = ventana(payload, &gates, &deriva, hoy, ahora, tz);
    let cob = super::carga::cobertura_final(payload, hoy);
    let atasc = super::carga::atascos(payload, ahora);
    let car = super::carga::carga(payload, ahora, tz);
    let mut parcial = json!({
        "esquema": 1,
        "t": ahora,
        "ventanas": {"1h": v1h, "hoy": vhoy},
        "ahora": {"carga": car, "atascos": atasc},
        "cobertura": cob,
        "relojes": super::relojes::relojes(payload, ahora, una_h, hoy),
        "tokens": super::enriquece::seccion_tokens(payload),
        "lineas": super::enriquece::lineas(payload),
        "ciclo": super::enriquece::ciclo(payload),
        "ayer": super::enriquece::ayer(payload),
        "en_curso": super::abierta::en_curso(payload),
        "sesiones": payload.get("muestra").map(super::roles::sesiones).unwrap_or(Value::Null),
    });
    parcial["razones"] = super::abierta::razones(payload, &parcial);
    parcial
}
