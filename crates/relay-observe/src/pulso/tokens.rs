//! Token summaries for devs and roles (RUST-81).
//!
//! Pure summaries over drained store rows: every window filters the same
//! rows by time, and tariffs arrive in the payload.
#![forbid(unsafe_code)]

use super::foto::pares;
use super::{countable_model, entero_o_decimal, mediana_f64, num, redondea0, tarifa};
use serde_json::{json, Value};

/// Token summary: count, total, p50, cache share and the three addends.
pub fn resumen_tokens(vals: &[Vec<Value>]) -> Value {
    let buenos: Vec<[f64; 3]> = vals
        .iter()
        .filter_map(|v| {
            if v.len() < 3 {
                return None;
            }
            let (a, b, c) = (num(&v[0])?, num(&v[1])?, num(&v[2])?);
            if a.fract() != 0.0 || b.fract() != 0.0 || c.fract() != 0.0 {
                return None;
            }
            Some([a, b, c])
        })
        .collect();
    if buenos.is_empty() {
        return json!({"n": 0, "total": null, "tok_p50": null, "cache_pct": null,
                      "entrada": null, "cache": null, "salida": null});
    }
    let totales: Vec<f64> = buenos.iter().map(|v| v[0] + v[1] + v[2]).collect();
    let (entrada, cache, salida) = buenos.iter().fold((0.0, 0.0, 0.0), |(e, c, s), v| {
        (e + v[0], c + v[1], s + v[2])
    });
    let den = entrada + cache;
    json!({
        "n": buenos.len(),
        "total": entero_o_decimal(totales.iter().sum()),
        "tok_p50": mediana_f64(totales).map(entero_o_decimal).unwrap_or(Value::Null),
        "cache_pct": if den != 0.0 { Value::from(redondea0(100.0 * cache / den)) } else { Value::Null },
        "entrada": entero_o_decimal(entrada),
        "cache": entero_o_decimal(cache),
        "salida": entero_o_decimal(salida),
    })
}

/// USD of a summary at a tariff; without tariff or addends it is blind.
pub fn costo_usd(resumen: &Value, tar: Option<[f64; 3]>) -> Option<f64> {
    let t = tar?;
    let e = num(resumen.get("entrada")?)?;
    let c = num(resumen.get("cache")?)?;
    let s = num(resumen.get("salida")?)?;
    Some((e * t[0] + c * t[1] + s * t[2]).round_ties_even() / 1_000_000.0)
}

/// One unified store row: role, mailbox, harness and model joined at the
/// bridge, with the flat token trio of one harness message.
struct FilaUnica {
    rol: String,
    modelo: Option<String>,
    buzon: Option<String>,
    harness: Option<String>,
    trio: [f64; 3],
}

/// A unified `tokens` row, or `None` without a numeric trio (never zero,
/// never estimated: the harness readers already drop those).
fn fila_unica(ev: &Value) -> Option<FilaUnica> {
    let trio = [
        num(ev.get("entrada")?)?,
        num(ev.get("cache")?)?,
        num(ev.get("salida")?)?,
    ];
    let opt_s = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_string);
    Some(FilaUnica {
        rol: ev
            .get("rol")
            .and_then(Value::as_str)
            .map_or_else(|| "dev".to_string(), |r| r.to_lowercase()),
        modelo: opt_s(ev.get("modelo")),
        buzon: opt_s(ev.get("buzon")),
        harness: opt_s(ev.get("harness")),
        trio,
    })
}

fn trio_resumen(triples: &[[f64; 3]]) -> Value {
    resumen_tokens(
        &triples
            .iter()
            .map(|t| vec![json!(t[0]), json!(t[1]), json!(t[2])])
            .collect::<Vec<_>>(),
    )
}

/// Token sections for devs and roles over the single store source.
pub fn seccion_tokens(payload: &Value) -> Value {
    let ahora = payload.get("ahora_ts").and_then(num).unwrap_or(0.0);
    let hoy = payload.get("hoy_ts").and_then(num).unwrap_or(0.0);
    let una_h = payload.get("un_hora_ts").and_then(num).unwrap_or(0.0);
    let mes = payload.get("inicio_mes_ts").and_then(num).unwrap_or(0.0);
    let anterior = payload
        .get("inicio_anterior_ts")
        .and_then(num)
        .unwrap_or(0.0);
    let precios = payload.get("precios").unwrap_or(&Value::Null);
    let filas_fuente = pares(payload, "tokens");
    let ventanas = [
        ("1h", una_h, ahora),
        ("hoy", hoy, ahora),
        ("mes", mes, ahora),
        ("anterior", anterior, mes),
    ];
    // Dev trios by model for the two short windows (the `devs` section);
    // role rows by (role, model, mailbox) for the four windows. Every window
    // filters the same rows: a session on two models always yields two rows.
    let mut devs_raw: [std::collections::HashMap<String, Vec<[f64; 3]>>; 2] = [
        std::collections::HashMap::new(),
        std::collections::HashMap::new(),
    ];
    let mut roles: std::collections::HashMap<String, [Vec<[f64; 3]>; 4]> =
        std::collections::HashMap::new();
    let mut harness_de: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    // Blind sentinels from the store (see `Tienda::pares`): a registered
    // session whose harness has no reader, or whose store is unreadable,
    // never yields trios, so it arrives flagging `ciego` with its `razon`.
    // The rows below transcribe that reason verbatim; they never invent
    // one, and a quiet window of a readable source never lands here (it
    // stays a `0` cell on its data row).
    let mut blind: std::collections::BTreeMap<String, (Value, Value, Value, Value, Value)> =
        std::collections::BTreeMap::new();
    let clave_rol = |rol: &str, modelo: &str, buzon: &str| format!("{rol}|{modelo}|{buzon}");
    for (t, ev) in &filas_fuente {
        if ev.get("ciego").and_then(Value::as_bool).unwrap_or(false) {
            let rol = ev
                .get("rol")
                .and_then(Value::as_str)
                .map_or_else(|| "dev".to_string(), |r| r.to_lowercase());
            let modelo = ev.get("modelo").cloned().unwrap_or(Value::Null);
            let buzon = ev.get("buzon").cloned().unwrap_or(Value::Null);
            let harness = ev.get("harness").cloned().unwrap_or(Value::Null);
            let razon = ev.get("razon").cloned().unwrap_or(Value::Null);
            let clave = format!(
                "{rol}|{}|{}|{}|{}",
                modelo.as_str().unwrap_or("None"),
                buzon.as_str().unwrap_or("None"),
                harness.as_str().unwrap_or(""),
                razon.as_str().unwrap_or(""),
            );
            blind
                .entry(clave)
                .or_insert((json!(rol), buzon, harness, modelo, razon));
            continue;
        }
        let Some(f) = fila_unica(ev) else {
            continue;
        };
        // Only the `<synthetic>` sampler mark stays out of the token count,
        // here in the reader. Rows without a model still count (as None,
        // without USD, never named under `sin tarifa`).
        if !countable_model(f.modelo.as_deref()) {
            continue;
        }
        let k = clave_rol(
            &f.rol,
            &f.modelo.clone().unwrap_or("None".to_string()),
            &f.buzon.clone().unwrap_or("None".to_string()),
        );
        // The displayed harness is the first in sort order, so a group
        // spanning harnesses still renders one stable row.
        if let Some(nuevo) = &f.harness {
            harness_de
                .entry(k.clone())
                .and_modify(|h| {
                    if nuevo < h {
                        *h = nuevo.clone();
                    }
                })
                .or_insert(nuevo.clone());
        }
        for (vi, (_, desde, hasta)) in ventanas.iter().enumerate() {
            if *desde <= *t && *t <= *hasta {
                roles.entry(k.clone()).or_default()[vi].push(f.trio);
                if f.rol == "dev" && vi < 2 {
                    devs_raw[vi]
                        .entry(f.modelo.clone().unwrap_or("—".to_string()))
                        .or_default()
                        .push(f.trio);
                }
            }
        }
    }
    let faltan: Vec<String> = devs_raw[1]
        .keys()
        .filter(|m| !devs_raw[0].contains_key(*m))
        .cloned()
        .collect();
    for m in faltan {
        devs_raw[0].entry(m).or_default();
    }
    let mut devs = json!({});
    for (v, wi) in [("1h", 0), ("hoy", 1)] {
        let triples: Vec<[f64; 3]> = devs_raw[wi].values().flatten().cloned().collect();
        let mut r = trio_resumen(&triples);
        let mut por_modelo = json!({});
        let mut nombres: Vec<String> = devs_raw[wi].keys().cloned().collect();
        nombres.sort();
        for n in nombres {
            por_modelo[n.clone()] = trio_resumen(&devs_raw[wi][&n]);
        }
        r["por_modelo"] = por_modelo;
        devs[v] = r;
    }
    let mut claves: Vec<String> = roles.keys().cloned().collect();
    claves.sort_by(|a, b| {
        let (pa, pb) = (
            a.split('|').collect::<Vec<_>>(),
            b.split('|').collect::<Vec<_>>(),
        );
        // Role, then mailbox, then model: rows come from a hash map, so
        // without the model tiebreak two models on one mailbox could flip
        // order between refreshes.
        pa[0]
            .cmp(pb[0])
            .then(pa[2].cmp(pb[2]))
            .then(pa[1].cmp(pb[1]))
    });
    let mut filas: Vec<Value> = Vec::new();
    for k in claves {
        let partes: Vec<&str> = k.split('|').collect();
        let (rol, modelo, buzon) = (partes[0], partes[1], partes[2]);
        let harness = harness_de.get(&k).cloned().unwrap_or_default();
        let res: Vec<Value> = roles[&k].iter().map(|v| trio_resumen(v)).collect();
        let tar = if modelo == "None" {
            None
        } else {
            tarifa(precios, Some(modelo))
        };
        let ciega = |r: &Value| r.get("total").and_then(num).unwrap_or(0.0) as i64;
        let n = |i: usize| res[i].get("n").cloned().unwrap_or(json!(0));
        let tok = |i: usize| res[i].get("total").cloned().unwrap_or(Value::Null);
        let pct = |i: usize| res[i].get("cache_pct").cloned().unwrap_or(Value::Null);
        let usd = |i: usize| {
            costo_usd(&res[i], tar)
                .map(Value::from)
                .unwrap_or(Value::Null)
        };
        let h_n = res[1].get("n").and_then(Value::as_u64).unwrap_or(0);
        filas.push(json!({
            "rol": rol,
            "buzon": if buzon == "None" { Value::Null } else { Value::from(buzon) },
            "harness": if harness.is_empty() { Value::Null } else { Value::from(harness.as_str()) },
            "modelo": if modelo == "None" { Value::Null } else { Value::from(modelo) },
            "n": if h_n > 0 { n(1) } else { n(0) },
            // Read off the store, so never blind: a data row only exists
            // where the reader delivered trios.
            "ciego": false,
            "razon": Value::Null,
            "1h": {"tokens": tok(0), "cache_pct": pct(0), "costo_usd": usd(0)},
            "hoy": {"tokens": tok(1), "cache_pct": pct(1), "costo_usd": usd(1)},
            "mes": {"tokens": tok(2), "cache_pct": pct(2), "costo_usd": usd(2),
                    "ciego_tokens": if tar.is_none() { Value::from(ciega(&res[2])) } else { Value::from(0) }},
            "anterior": {"tokens": tok(3), "costo_usd": usd(3),
                         "ciego_tokens": if tar.is_none() { Value::from(ciega(&res[3])) } else { Value::from(0) }},
        }));
    }
    // One row per blind sentinel, after the data rows (deterministic: the
    // map iterates in key order). Every window reads null — the panel shows
    // `ciego` with the transcribed reason — and the tariff-less counters
    // stay zero: a blind row is missing data, never untariffed tokens.
    for (rol, buzon, harness, modelo, razon) in blind.into_values() {
        filas.push(json!({
            "rol": rol,
            "buzon": buzon,
            "harness": harness,
            "modelo": modelo,
            "n": 1,
            "ciego": true,
            "razon": razon,
            "1h": {"tokens": Value::Null, "cache_pct": Value::Null, "costo_usd": Value::Null},
            "hoy": {"tokens": Value::Null, "cache_pct": Value::Null, "costo_usd": Value::Null},
            "mes": {"tokens": Value::Null, "cache_pct": Value::Null, "costo_usd": Value::Null, "ciego_tokens": 0},
            "anterior": {"tokens": Value::Null, "costo_usd": Value::Null, "ciego_tokens": 0},
        }));
    }
    let desde_tok = payload.get("tokens_desde").and_then(num);
    let mes_parcial = desde_tok.is_none() || desde_tok.is_some_and(|d| d > mes);
    let ant_parcial = desde_tok.is_none() || desde_tok.is_some_and(|d| d > anterior);
    json!({
        "devs": devs,
        "roles": filas,
        "mes": {"parcial": mes_parcial, "anterior": {"parcial": ant_parcial}},
        "cobertura": {"tokens": {
            "ciego": payload.get("tokens_ausente").and_then(Value::as_bool).unwrap_or(true) || desde_tok.is_none(),
            "registro": "tokens",
        }},
    })
}
