//! Enrichment over drained inputs: lines, cycle and yesterday (RUST-81).
//!
//! Token summaries live in [`super::tokens`]; the open queue and the gate
//! and background reasons live in [`super::abierta`]. Every section reads
//! the same drained payload as the windows module.
#![forbid(unsafe_code)]

pub use super::tokens::seccion_tokens;

use super::foto::pares;
use super::sellos::epocho;
use super::tokens::{resumen_tokens, tokens_en_ventana};
use super::{num, redondea1, TRAMOS_CICLO};
use serde_json::{json, Value};

fn trio_total(triples: &[[f64; 3]]) -> Option<Value> {
    let vals: Vec<Vec<Value>> = triples
        .iter()
        .map(|t| vec![json!(t[0]), json!(t[1]), json!(t[2])])
        .collect();
    resumen_tokens(&vals).get("total").cloned()
}

fn sesion_buzon(ev: &Value) -> Option<(Vec<f64>, String)> {
    let vals = [
        ev.get("gen_ai.usage.input_tokens")?,
        ev.get("gen_ai.usage.cache_read.input_tokens")?,
        ev.get("gen_ai.usage.output_tokens")?,
    ];
    let trio: Vec<f64> = vals.iter().filter_map(|v| num(v)).collect();
    if trio.len() != 3 || trio.iter().any(|x| x.fract() != 0.0) {
        return None;
    }
    let buzon = ev.get("buzon").and_then(Value::as_str)?.to_string();
    Some((trio, buzon))
}

/// Per-PM lines: launches, relaunches, merges and tokens over drained data.
pub fn lineas(payload: &Value) -> Value {
    let ahora = payload.get("ahora_ts").and_then(num).unwrap_or(0.0);
    let una_h = payload.get("un_hora_ts").and_then(num).unwrap_or(0.0);
    let hoy = payload.get("hoy_ts").and_then(num).unwrap_or(0.0);
    let tz = payload.get("tz_offset_s").and_then(num).unwrap_or(0.0);
    let lanz: Vec<(f64, Value)> = payload
        .get("lanzamientos")
        .and_then(Value::as_object)
        .map(|o| {
            o.values()
                .filter_map(|e| {
                    let t = epocho(e.get("ts").unwrap_or(&Value::Null))
                        .or_else(|| epocho(e.get("created").unwrap_or(&Value::Null)))?;
                    Some((t, e.clone()))
                })
                .collect()
        })
        .unwrap_or_default();
    let mut pms: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (_, e) in &lanz {
        if let Some(pm) = e.get("pm").and_then(Value::as_str) {
            pms.insert(pm.to_string());
        }
    }
    for d in payload
        .get("por_lanzar")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        if let Some(pm) = d.get("pm").and_then(Value::as_str) {
            pms.insert(pm.to_string());
        }
    }
    for fila in payload
        .get("abiertas")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        if let Some(pm) = fila.get(3).and_then(Value::as_str) {
            pms.insert(pm.to_string());
        }
    }
    let toks = pares(payload, "tokens");
    for (_, ev) in &toks {
        if let Some(b) = ev.get("buzon").and_then(Value::as_str) {
            pms.insert(b.to_string());
        }
    }
    for (_, ev) in pares(payload, "metricas_dev") {
        if let Some((_, b)) = sesion_buzon(ev) {
            if ahora - 86400.0 <= 0.0 || true {
                pms.insert(b);
            }
        }
    }
    let mut por_ticket: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    let mut ordenados: Vec<(f64, Value)> = lanz.clone();
    ordenados.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    for (_, e) in &ordenados {
        if let (Some(tk), Some(pm)) = (
            e.get("ticket").and_then(Value::as_str),
            e.get("pm").and_then(Value::as_str),
        ) {
            por_ticket
                .entry(tk.to_string())
                .or_insert_with(|| pm.to_string());
        }
    }
    let gates = pares(payload, "gates");
    let metricas = pares(payload, "metricas_dev");
    // Borrowed once outside the per-PM loop: one scan, no clone per mailbox.
    let wakes = pares(payload, "wakes");
    let cob = payload
        .get("tokens_ausente")
        .and_then(Value::as_bool)
        .unwrap_or(true)
        || payload.get("tokens_desde").and_then(num).is_none();
    let mut out = json!({
        "cobertura": {"tokens": {"ciego": cob, "registro": "tokens"}},
    });
    for (ventana, desde) in [("1h", una_h), ("hoy", hoy)] {
        let mut nombres: Vec<String> = pms.iter().cloned().collect();
        nombres.sort();
        let mut filas = Vec::new();
        for pm in nombres {
            let propios: Vec<(f64, Value)> = lanz
                .iter()
                .filter(|(t, e)| {
                    desde <= *t && *t <= ahora && e.get("pm").and_then(Value::as_str) == Some(&pm)
                })
                .map(|(t, e)| (*t, e.clone()))
                .collect();
            let relanz = propios
                .iter()
                .filter(|(_, e)| {
                    matches!(e.get("retry"), Some(Value::Number(_)))
                        && e.get("retry").and_then(Value::as_i64).unwrap_or(0) > 0
                })
                .count();
            let ses: Vec<[f64; 3]> = metricas
                .iter()
                .filter(|(t, _)| desde <= *t && *t <= ahora)
                .filter_map(|(_, ev)| sesion_buzon(ev))
                .filter(|(_, b)| b == &pm)
                .map(|(trio, _)| [trio[0], trio[1], trio[2]])
                .collect();
            let tok_d = trio_total(&ses).unwrap_or(Value::Null);
            let mues: Vec<[f64; 3]> = toks
                .iter()
                .filter(|(t, _)| desde <= *t && *t <= ahora)
                .filter(|(_, ev)| ev.get("buzon").and_then(Value::as_str) == Some(&pm))
                .filter_map(|(_, ev)| tokens_en_ventana(ev, desde, ahora, tz))
                .collect();
            let tok_p = trio_total(&mues).unwrap_or(Value::Null);
            let merges = gates
                .iter()
                .filter(|(t, _)| desde <= *t && *t <= ahora)
                .filter(|(_, ev)| {
                    ev.get("etapa").and_then(Value::as_str) == Some("mergear-total")
                        && ev.get("resultado").and_then(Value::as_str) == Some("ok")
                        && por_ticket
                            .get(ev.get("ticket").and_then(Value::as_str).unwrap_or(""))
                            .map(String::as_str)
                            == Some(pm.as_str())
                        || ev.get("pm").and_then(Value::as_str) == Some(pm.as_str())
                            && ev.get("etapa").and_then(Value::as_str) == Some("mergear-total")
                            && ev.get("resultado").and_then(Value::as_str) == Some("ok")
                })
                .count();
            let despi = wakes
                .iter()
                .filter(|(t, _)| desde <= *t && *t <= ahora)
                .filter_map(|(t, ev)| {
                    if ev.get(1).and_then(Value::as_str) == Some(pm.as_str()) {
                        Some(*t)
                    } else {
                        None
                    }
                })
                .fold(None::<f64>, |a, b| Some(a.map_or(b, |x: f64| x.max(b))));
            let harness = toks
                .iter()
                .filter_map(|(_, ev)| {
                    if ev.get("buzon").and_then(Value::as_str) == Some(pm.as_str()) {
                        ev.get("harness").and_then(Value::as_str)
                    } else {
                        None
                    }
                })
                .next()
                .map(str::to_string);
            let merges_n = merges as f64;
            let tok_por_merge = match (tok_d.as_f64(), merges_n) {
                (Some(t), m) if m > 0.0 => Value::from((t / m).round() as i64),
                _ => Value::Null,
            };
            filas.push(json!({
                "pm": pm, "harness": harness,
                "desp": despi.map(|d| Value::from(redondea1((ahora - d) / 60.0))).unwrap_or(Value::Null),
                "lanz": propios.len(), "relanz": relanz, "merges": merges,
                "tok_devs": tok_d, "tok_pm": tok_p,
                "tok_por_merge": tok_por_merge,
            }));
        }
        out[ventana] = Value::from(filas);
    }
    out
}

fn ciclo_tramos(
    gates: &[(f64, &Value)],
    lanz_min: &std::collections::HashMap<String, f64>,
    verde: &std::collections::HashMap<String, f64>,
    aprob_min: &std::collections::HashMap<String, f64>,
    desde: f64,
    hasta: f64,
) -> Value {
    let mut tramos: std::collections::HashMap<&str, Vec<f64>> =
        TRAMOS_CICLO.iter().map(|c| (*c, Vec::new())).collect();
    for (_, ev) in gates.iter().filter(|(t, _)| desde <= *t && *t <= hasta) {
        if ev.get("etapa").and_then(Value::as_str) != Some("mergear-total")
            || ev.get("resultado").and_then(Value::as_str) != Some("ok")
        {
            continue;
        }
        let (pr, tk) = (
            ev.get("pr").and_then(Value::as_i64),
            ev.get("ticket").and_then(Value::as_str),
        );
        if pr.is_none() {
            continue;
        }
        let main = ev.get("inicio").and_then(num);
        let a = tk.and_then(|k| lanz_min.get(k).copied());
        let v = pr
            .and_then(|p| verde.get(&p.to_string()).copied())
            .or_else(|| tk.and_then(|k| verde.get(k).copied()));
        let b = pr.and_then(|p| aprob_min.get(&p.to_string()).copied());
        let (Some(a), Some(v), Some(b), Some(main)) = (a, v, b, main) else {
            continue;
        };
        if !(a <= v && v <= b && b <= main) {
            continue;
        }
        tramos.get_mut("lanzar_entrega").unwrap().push(v - a);
        tramos.get_mut("entrega_aprobada").unwrap().push(b - v);
        tramos.get_mut("aprobada_main").unwrap().push(main - b);
        tramos.get_mut("total").unwrap().push(main - a);
    }
    let total_n = tramos["total"].len();
    let mut out = json!({"n": total_n});
    for c in TRAMOS_CICLO {
        let vals = &tramos[*c];
        let mediana = if vals.is_empty() {
            Value::Null
        } else {
            let mut xs = vals.clone();
            xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let m = if xs.len() % 2 == 1 {
                xs[xs.len() / 2]
            } else {
                (xs[xs.len() / 2 - 1] + xs[xs.len() / 2]) / 2.0
            };
            if m.fract() == 0.0 {
                json!(m as i64)
            } else {
                json!(m)
            }
        };
        out[c] = json!({"p50": mediana, "n": vals.len()});
    }
    out
}

/// Merge cycle today and yesterday at this hour, plus merges per hour.
pub fn ciclo(payload: &Value) -> Value {
    let ahora = payload.get("ahora_ts").and_then(num).unwrap_or(0.0);
    let hoy = payload.get("hoy_ts").and_then(num).unwrap_or(0.0);
    let gates = pares(payload, "gates");
    let mut lanz_min: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    if let Some(obj) = payload.get("lanzamientos").and_then(Value::as_object) {
        for e in obj.values() {
            let t = epocho(e.get("ts").unwrap_or(&Value::Null))
                .or_else(|| epocho(e.get("created").unwrap_or(&Value::Null)));
            if let (Some(t), Some(k)) = (t, e.get("ticket").and_then(Value::as_str)) {
                lanz_min
                    .entry(k.to_string())
                    .and_modify(|v| *v = v.min(t))
                    .or_insert(t);
            }
        }
    }
    let mut verde: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    for p in payload
        .get("pedidos")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        if p.get("tipo").and_then(Value::as_str) != Some("entrega")
            || p.get("estado").and_then(Value::as_str) != Some("ok")
        {
            continue;
        }
        let Some(fin) = epocho(p.get("fin").unwrap_or(&Value::Null)) else {
            continue;
        };
        for k in [
            p.get("pr").map(|v| v.to_string()),
            p.get("ticket").and_then(Value::as_str).map(str::to_string),
        ]
        .into_iter()
        .flatten()
        {
            verde.insert(k, fin);
        }
    }
    let mut aprob_min: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    for (t, ev) in pares(payload, "aprobaciones") {
        if let Some(pr) = ev.get("pr").map(|v| v.to_string()) {
            aprob_min
                .entry(pr)
                .and_modify(|v| *v = v.min(t))
                .or_insert(t);
        }
    }
    let (desde_ayer, hasta_ayer) = (hoy - 86400.0, hoy - 86400.0 + (ahora - hoy));
    let horas = (ahora - hoy) / 3600.0;
    let n_horas = horas.floor() as usize + 1;
    let mut por_hora = vec![0; n_horas];
    for (t, ev) in &gates {
        if hoy <= *t
            && *t <= ahora
            && ev.get("etapa").and_then(Value::as_str) == Some("mergear-total")
            && ev.get("resultado").and_then(Value::as_str) == Some("ok")
        {
            let i = ((*t - hoy) / 3600.0) as usize;
            if i < por_hora.len() {
                por_hora[i] += 1;
            }
        }
    }
    json!({
        "hoy": ciclo_tramos(&gates, &lanz_min, &verde, &aprob_min, hoy, ahora),
        "ayer": ciclo_tramos(&gates, &lanz_min, &verde, &aprob_min, desde_ayer, hasta_ayer),
        "merges_por_hora": por_hora,
    })
}

/// Yesterday at this hour: merges, deliveries, reds and gate wait.
pub fn ayer(payload: &Value) -> Value {
    let ahora = payload.get("ahora_ts").and_then(num).unwrap_or(0.0);
    let hoy = payload.get("hoy_ts").and_then(num).unwrap_or(0.0);
    let (desde, hasta) = (hoy - 86400.0, hoy - 86400.0 + (ahora - hoy));
    let gates = pares(payload, "gates");
    let espera: Vec<Value> = gates
        .iter()
        .filter(|(t, _)| desde <= *t && *t <= hasta)
        .filter_map(|(_, ev)| ev.get("espera_s").cloned())
        .filter(|v| num(v).is_some())
        .collect();
    let espera_refs: Vec<&Value> = espera.iter().collect();
    let merges = match payload.get("git_log").and_then(Value::as_array) {
        Some(lineas) => {
            let textos: Vec<&str> = lineas.iter().filter_map(Value::as_str).collect();
            super::sellos::merges_de_lineas(&textos, desde, hasta).len()
        }
        None => {
            let mut vistos = std::collections::HashSet::new();
            for (t, ev) in &gates {
                if desde <= *t
                    && *t <= hasta
                    && ev.get("etapa").and_then(Value::as_str) == Some("mergear-total")
                    && ev.get("resultado").and_then(Value::as_str) == Some("ok")
                {
                    vistos.insert(format!(
                        "{}|{}|{}",
                        ev.get("ticket").map(|v| v.to_string()).unwrap_or_default(),
                        ev.get("pr").map(|v| v.to_string()).unwrap_or_default(),
                        ev.get("inicio").map(|v| v.to_string()).unwrap_or_default()
                    ));
                }
            }
            vistos.len()
        }
    };
    json!({
        "desde": desde, "hasta": hasta, "merges": merges,
        "entregas": gates.iter().filter(|(t, ev)| desde <= *t && *t <= hasta && super::es_entrega(ev)).count(),
        "rojos": gates.iter().filter(|(t, ev)| desde <= *t && *t <= hasta && super::es_rojo_real(ev)).count(),
        "espera": {"p50": super::mediana_val(&espera_refs), "p90": super::p90_val(&espera_refs)},
    })
}
