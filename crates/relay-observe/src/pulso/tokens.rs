//! Token summaries for devs and roles (RUST-81).
//!
//! Pure summaries over drained metric and token samples; tariffs and the
//! sampling window arrive in the payload.
#![forbid(unsafe_code)]

use super::foto::pares;
use super::sellos::epocho;
use super::{countable_model, dia_de, entero_o_decimal, mediana_f64, num, redondea0, tarifa};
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

fn tokens_de_fila(tok: &Value) -> Option<[f64; 3]> {
    let v = tok.as_object()?;
    Some([
        num(v.get("entrada")?)?,
        num(v.get("cache")?)?,
        num(v.get("salida")?)?,
    ])
}

/// Tokens of one sample inside a window; a gap splits across days.
pub fn tokens_en_ventana(ev: &Value, desde: f64, hasta: f64, tz_off: f64) -> Option<[f64; 3]> {
    let v = tokens_de_fila(ev.get("tokens")?)?;
    if ev
        .get("hueco")
        .is_some_and(|h| !h.is_null() && h != &Value::Bool(false))
    {
        let momento = |v: &Value| v.as_f64().or_else(|| epocho(v));
        let (ini, fin) = (momento(ev.get("desde")?)?, momento(ev.get("hasta")?)?);
        if fin <= ini {
            return None;
        }
        let (lo, hi, total) = (desde.max(ini), hasta.min(fin), fin - ini);
        if hi <= lo {
            return None;
        }
        let mut cortes = vec![ini];
        let mut dia = (dia_de(ini, tz_off) as f64) * 86400.0 - tz_off;
        loop {
            let borde = dia + 86400.0;
            if borde >= fin {
                break;
            }
            cortes.push(borde);
            dia += 86400.0;
        }
        cortes.push(fin);
        let mut out = [0.0; 3];
        for i in 0..3 {
            let mut parte = 0.0;
            for w in cortes.windows(2) {
                let (a2, b2) = (w[0].max(lo), w[1].min(hi));
                if b2 > a2 {
                    parte += (v[i] * (b2 - ini) / total).round_ties_even()
                        - (v[i] * (a2 - ini) / total).round_ties_even();
                }
            }
            out[i] = parte;
        }
        return Some(out);
    }
    Some(v)
}

/// One dev metric row: model, token trio, mailbox and harness.
type SesionTok = (String, [f64; 3], Option<String>, Option<String>);

/// (model, [in, cache, out], buzon, harness) of one dev metric row.
///
/// Only `<synthetic>` sampler marks answer `None`; rows without a named
/// model still count under `"None"`, and all-zero trios (heartbeats without
/// measurable usage) answer `None`.
fn sesion_tok(ev: &Value) -> Option<SesionTok> {
    let vals = [
        ev.get("gen_ai.usage.input_tokens")?,
        ev.get("gen_ai.usage.cache_read.input_tokens")?,
        ev.get("gen_ai.usage.output_tokens")?,
    ];
    let trio: Vec<f64> = vals.iter().filter_map(|v| num(v)).collect();
    if trio.len() != 3 || trio.iter().any(|x| x.fract() != 0.0) {
        return None;
    }
    if trio.iter().sum::<f64>() == 0.0 {
        return None;
    }
    let raw = ev.get("gen_ai.request.model").and_then(Value::as_str);
    if !countable_model(raw) {
        return None;
    }
    let modelo = raw.filter(|m| !m.is_empty()).unwrap_or("None").to_string();
    let opt_s = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_string);
    Some((
        modelo.to_string(),
        [trio[0], trio[1], trio[2]],
        opt_s(ev.get("buzon")),
        opt_s(ev.get("harness")),
    ))
}

fn trio_resumen(triples: &[[f64; 3]]) -> Value {
    resumen_tokens(
        &triples
            .iter()
            .map(|t| vec![json!(t[0]), json!(t[1]), json!(t[2])])
            .collect::<Vec<_>>(),
    )
}

/// Token sections for devs (metrics) and roles (tokens log).
pub fn seccion_tokens(payload: &Value) -> Value {
    let ahora = payload.get("ahora_ts").and_then(num).unwrap_or(0.0);
    let hoy = payload.get("hoy_ts").and_then(num).unwrap_or(0.0);
    let una_h = payload.get("un_hora_ts").and_then(num).unwrap_or(0.0);
    let mes = payload.get("inicio_mes_ts").and_then(num).unwrap_or(0.0);
    let anterior = payload
        .get("inicio_anterior_ts")
        .and_then(num)
        .unwrap_or(0.0);
    let tz = payload.get("tz_offset_s").and_then(num).unwrap_or(0.0);
    let precios = payload.get("precios").unwrap_or(&Value::Null);
    let metricas = pares(payload, "metricas_dev");
    let toks = pares(payload, "tokens");
    let toks_mes = pares(payload, "tokens_mes");
    let modelos_pm = payload.get("pm_modelos").and_then(Value::as_object);
    let ventanas = [
        ("1h", una_h, ahora),
        ("hoy", hoy, ahora),
        ("mes", mes, ahora),
        ("anterior", anterior, mes),
    ];
    let mut pm_raw: [std::collections::HashMap<String, Vec<[f64; 3]>>; 2] = [
        std::collections::HashMap::new(),
        std::collections::HashMap::new(),
    ];
    let mut roles: std::collections::HashMap<String, [Vec<[f64; 3]>; 4]> =
        std::collections::HashMap::new();
    let clave_rol = |rol: &str, modelo: &str, buzon: &str, harness: &str| {
        format!("{rol}|{modelo}|{buzon}|{harness}")
    };
    for (vi, (v, desde, hasta)) in ventanas.iter().enumerate() {
        let ses: Vec<SesionTok> = metricas
            .iter()
            .filter(|(t, _)| *desde <= *t && *t <= *hasta)
            .filter_map(|(_, ev)| sesion_tok(ev))
            .collect();
        if *v == "1h" || *v == "hoy" {
            let wi = if *v == "1h" { 0 } else { 1 };
            for s in &ses {
                pm_raw[wi].entry(s.0.clone()).or_default().push(s.1);
            }
        }
        for s in &ses {
            roles
                .entry(clave_rol(
                    "dev",
                    &s.0,
                    "None",
                    &s.3.clone().unwrap_or("None".to_string()),
                ))
                .or_default()[vi]
                .push(s.1);
        }
        let fuente = if *v == "1h" || *v == "hoy" {
            &toks
        } else {
            &toks_mes
        };
        for (_, ev) in fuente.iter().filter(|(t, _)| *desde <= *t && *t <= *hasta) {
            let rol = ev.get("rol").and_then(Value::as_str).unwrap_or("pm");
            let mut modelo = ev.get("modelo").and_then(Value::as_str).map(str::to_string);
            if modelo.as_deref().is_none_or(str::is_empty) && rol.starts_with("pm") {
                if let Some(sid) = ev.get("sesion").and_then(Value::as_str) {
                    modelo = modelos_pm
                        .and_then(|m| m.get(sid))
                        .and_then(Value::as_str)
                        .map(str::to_string);
                }
            }
            // Only the `<synthetic>` sampler mark stays out of the token
            // count, here in the reader. Rows without a model still count
            // under `"None"`.
            if !countable_model(modelo.as_deref()) {
                continue;
            }
            let modelo_key = modelo
                .as_deref()
                .filter(|m| !m.is_empty())
                .unwrap_or("None");
            let buzon = ev.get("buzon").and_then(Value::as_str).map(str::to_string);
            let harness = ev
                .get("harness")
                .and_then(Value::as_str)
                .map(str::to_string);
            let k = clave_rol(
                rol,
                modelo_key,
                &buzon.clone().unwrap_or("None".to_string()),
                &harness.clone().unwrap_or("None".to_string()),
            );
            // Heartbeat rows without measurable usage stay out of the count.
            if let Some(trio) = tokens_en_ventana(ev, *desde, *hasta, tz) {
                if trio.iter().sum::<f64>() != 0.0 {
                    roles.entry(k).or_default()[vi].push(trio);
                }
            }
        }
    }
    let faltan: Vec<String> = pm_raw[1]
        .keys()
        .filter(|m| !pm_raw[0].contains_key(*m))
        .cloned()
        .collect();
    for m in faltan {
        pm_raw[0].entry(m).or_default();
    }
    let mut devs = json!({});
    for (v, wi) in [("1h", 0), ("hoy", 1)] {
        let triples: Vec<[f64; 3]> = pm_raw[wi].values().flatten().cloned().collect();
        let mut r = trio_resumen(&triples);
        let mut por_modelo = json!({});
        let mut nombres: Vec<String> = pm_raw[wi].keys().cloned().collect();
        nombres.sort();
        for n in nombres {
            por_modelo[n.clone()] = trio_resumen(&pm_raw[wi][&n]);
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
        pa[0].cmp(pb[0]).then(pa[2].cmp(pb[2]))
    });
    let mut filas: Vec<Value> = Vec::new();
    for k in claves {
        let partes: Vec<&str> = k.split('|').collect();
        let (rol, modelo, buzon, harness) = (partes[0], partes[1], partes[2], partes[3]);
        let res: Vec<Value> = roles[&k].iter().map(|v| trio_resumen(v)).collect();
        // Rows without a model keep model None and never carry USD: there
        // is no tariff to apply and nothing to name under `sin tarifa`.
        let tar = if modelo == "None" {
            None
        } else {
            tarifa(precios, Some(modelo))
        };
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
            "harness": if harness == "None" { Value::Null } else { Value::from(harness) },
            "modelo": if modelo == "None" { Value::Null } else { Value::from(modelo) },
            "n": if h_n > 0 { n(1) } else { n(0) },
            "1h": {"tokens": tok(0), "cache_pct": pct(0), "costo_usd": usd(0)},
            "hoy": {"tokens": tok(1), "cache_pct": pct(1), "costo_usd": usd(1)},
            "mes": {"tokens": tok(2), "cache_pct": pct(2), "costo_usd": usd(2)},
            "anterior": {"tokens": tok(3), "costo_usd": usd(3)},
            "ciego": res[0].get("total").is_none_or(|v| v.is_null())
                && res[1].get("total").is_none_or(|v| v.is_null()),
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
