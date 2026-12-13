//! Indicators for `observa`: the table and the snapshot over the drained
//! context. Every decision lives here; callers only read files and render.

use super::formato::{dia_de, epoch_valor, flotante, mediana};
use crate::pulso;
use serde_json::{json, Map, Value};

fn str_de(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".to_string(),
        Value::Number(n) => format!("{n}"),
        Value::Bool(b) => format!("{b}"),
        _ => v.to_string(),
    }
}

/// Integer counter at `obj[campo]`, 0 when absent or not an integer.
fn contador(obj: &Value, campo: &str) -> i64 {
    obj[campo].as_i64().unwrap_or(0)
}

/// Sorted `key<sep>value` lines; value is the entry or its `campo`; `sin` skips one key.
fn lista_ordenada(o: &Value, campo: Option<&str>, sep: &str, sin: Option<&str>) -> Vec<String> {
    let Some(m) = o.as_object() else {
        return vec![];
    };
    let mut ks: Vec<&String> = m.keys().filter(|k| Some(k.as_str()) != sin).collect();
    ks.sort();
    ks.iter()
        .map(|k| {
            let v = match campo {
                Some(f) => &m[*k][f],
                None => &m[*k],
            };
            format!("{k}{sep}{}", v.as_i64().unwrap_or(0))
        })
        .collect()
}

/// Sorted per-day `day: n` lines; entry counter, or the counter at `campo`.
fn por_dia(obj: &Value, campo: Option<&str>) -> Vec<String> {
    lista_ordenada(obj, campo, ": ", None)
}

/// Sorted keys of an object, empty when it is not one.
fn claves_ordenadas(obj: &Value) -> Vec<String> {
    let mut ks: Vec<String> = vec![];
    if let Some(m) = obj.as_object() {
        ks = m.keys().cloned().collect();
    }
    ks.sort();
    ks
}

/// `json!(v)` when there is something to report, null otherwise.
fn si_hay(n: i64, v: i64) -> Value {
    match n > 0 {
        true => json!(v),
        false => Value::Null,
    }
}

/// Counter pair plus its text: the plain `c_*` return shape.
fn par(a: i64, b: i64, texto: String) -> (Value, Value, String) {
    (json!(a), json!(b), texto)
}

pub fn c_segundo_plano(c: &Value) -> (Value, Value, String) {
    let b = &c["bloq"];
    let sp = contador(b, "segundo_plano");
    (
        json!(sp),
        json!(sp),
        format!(
            "bloqueos={sp} ({}); solo-lectura={} inbox={} (candidatos a falso positivo)",
            por_dia(&b["por_dia"], Some("segundo_plano")).join(", "),
            contador(b, "solo_lectura"),
            contador(b, "inbox_read"),
        ),
    )
}

pub fn c_guard_otras(c: &Value) -> (Value, Value, String) {
    let b = &c["bloq"];
    let suma: i64 = b["por_regla"].as_object().map_or(0, |m| {
        m.iter()
            .filter(|(k, _)| k.as_str() != "segundo-plano")
            .map(|(_, v)| v.as_i64().unwrap_or(0))
            .sum()
    });
    let reglas = lista_ordenada(&b["por_regla"], None, "=", Some("segundo-plano"));
    let np = contador(b, "no_parsean");
    (
        json!(suma),
        json!(np),
        format!(
            "{}; no-parsean={np}",
            if reglas.is_empty() {
                "-".to_string()
            } else {
                reglas.join(", ")
            }
        ),
    )
}

/// `gates_resumen`: real reds, top failing tests, mixed trees.
pub fn gates_resumen(filas: &[Value]) -> Value {
    let rojos: Vec<&Value> = filas.iter().filter(|f| pulso::es_rojo_real(f)).collect();
    let mut top: Vec<(String, i64, usize)> = vec![];
    let mut sin = 0i64;
    for f in &rojos {
        match f.get("fallos").and_then(Value::as_array) {
            Some(fs) if !fs.is_empty() => {
                for t in fs {
                    let crudo = t
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| t.to_string());
                    let nombre: String = crudo.chars().take(160).collect();
                    if let Some(e) = top.iter_mut().find(|(n, _, _)| *n == nombre) {
                        e.1 += 1;
                    } else {
                        top.push((nombre, 1, top.len()));
                    }
                }
            }
            _ => sin += 1,
        }
    }
    top.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)));
    top.truncate(5);
    let mut arboles: Map<String, Value> = Map::new();
    for f in filas {
        let arbol = f
            .get("tree")
            .or_else(|| f.get("arbol"))
            .and_then(Value::as_str);
        let arbol = arbol.map(str::to_string);
        if let Some(a) = arbol {
            let g = arboles.entry(a).or_insert(json!({"ok": 0, "rojo": 0}));
            if pulso::es_rojo_real(f) {
                g["rojo"] = json!(g["rojo"].as_i64().unwrap_or(0) + 1);
            } else if f.get("resultado").and_then(Value::as_str) == Some("ok") {
                g["ok"] = json!(g["ok"].as_i64().unwrap_or(0) + 1);
            }
        }
    }
    let mixtos = arboles
        .values()
        .filter(|g| g["ok"].as_i64().unwrap_or(0) > 0 && g["rojo"].as_i64().unwrap_or(0) > 0)
        .count();
    json!({
        "rojos": rojos.len(),
        "sin_fallos": sin,
        "top_fallos": top.iter().map(|(t, n, _)| json!({"test": t, "n": n})).collect::<Vec<_>>(),
        "arboles_mixtos": mixtos,
        "arboles": arboles.len(),
    })
}

fn numericos<'a>(filas: impl Iterator<Item = &'a Value>, clave: &str) -> Vec<Value> {
    let mut d: Vec<Value> = filas
        .map(|f| f.get(clave).cloned().unwrap_or(Value::Null))
        .filter(|v| matches!(v, Value::Number(_)))
        .collect();
    d.sort_by(|a, b| {
        flotante(a)
            .partial_cmp(&flotante(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    d
}

/// `observa_gates`: volume, duration, reds, queue and warnings.
pub fn observa_gates(filas: &[Value]) -> Value {
    let resumen = gates_resumen(filas);
    let durs = numericos(filas.iter(), "duracion_s");
    let cola: Vec<&Value> = filas
        .iter()
        .filter(|f| f.get("pr").is_none_or(Value::is_null))
        .collect();
    let cola_durs = numericos(cola.iter().copied(), "duracion_s");
    let mut por_dia: Map<String, Value> = Map::new();
    for f in filas {
        let dia = dia_de(f.get("inicio").and_then(Value::as_str));
        let e = por_dia.entry(dia).or_insert(json!(0));
        *e = json!(e.as_i64().unwrap_or(0) + 1);
    }
    let sin_rep = filas
        .iter()
        .filter(|f| {
            f.get("avisos").and_then(Value::as_array).is_some_and(|a| {
                a.iter()
                    .any(|x| x.as_str().is_some_and(|s| s.contains("sin reporte")))
            })
        })
        .count();
    let mediana_s = mediana(&durs);
    let max_s = durs.last().cloned().unwrap_or(Value::Null);
    let cola_med = mediana(&cola_durs);
    json!({
        "n": filas.len(), "ok": filas.iter().filter(|f| f.get("resultado").and_then(Value::as_str) == Some("ok")).count(),
        "rojos": resumen["rojos"], "mediana_s": mediana_s,
        "max_s": max_s,
        "cola_n": cola.len(),
        "cola_rojos": cola.iter().filter(|f| pulso::es_rojo_real(f)).count(),
        "cola_mediana_s": cola_med,
        "sin_reporte": sin_rep, "por_dia": por_dia,
        "sin_fallos": resumen["sin_fallos"], "top_fallos": resumen["top_fallos"],
        "arboles_mixtos": resumen["arboles_mixtos"], "arboles": resumen["arboles"],
    })
}

pub fn c_gate(c: &Value) -> (Value, Value, String) {
    let g = &c["gates"];
    let n = contador(g, "n");
    let ev = c["gates_ev"].as_array().cloned().unwrap_or_default();
    let cache = ev
        .iter()
        .filter(|e| pulso::clase_gate(e) == "cache")
        .count() as i64;
    let top: Vec<String> = g["top_fallos"]
        .as_array()
        .map(|ts| {
            ts.iter()
                .take(3)
                .map(|t| {
                    let nombre: String =
                        t["test"].as_str().unwrap_or("").chars().take(60).collect();
                    format!("{nombre}={}", t["n"].as_i64().unwrap_or(0))
                })
                .collect()
        })
        .unwrap_or_default();
    (
        json!(n),
        json!(cache),
        format!(
            "gates={n} mediana_s={} max_s={} rojos={} (sin_fallos={} top={}); cache={cache}",
            str_de(&g["mediana_s"]),
            str_de(&g["max_s"]),
            contador(g, "rojos"),
            contador(g, "sin_fallos"),
            if top.is_empty() {
                "-".to_string()
            } else {
                top.join(", ")
            },
        ),
    )
}

/// Key derived from the gates summary (same row, no second list).
pub fn c_campo(nombre: &str, c: &Value) -> (Value, Value, String) {
    let g = &c["gates"];
    let v = g[nombre].clone();
    let n = g["n"].clone();
    (v.clone(), n, format!("{nombre}={}", str_de(&v)))
}

pub fn c_vigilante(c: &Value) -> (Value, Value, String) {
    let v = &c["vig"];
    let d = contador(v, "destrabes");
    let it = contador(v, "interrupciones");
    (
        json!(d),
        json!(d + it),
        format!(
            "destrabes={d} interrupciones={it} ({})",
            por_dia(&v["por_dia"], None).join(", ")
        ),
    )
}

pub fn c_reap(c: &Value) -> (Value, Value, String) {
    let ev: Vec<Value> = c["reap_ev"].as_array().cloned().unwrap_or_default();
    let d = numericos(ev.iter(), "duracion_s");
    let n = ev.len() as i64;
    (
        json!(n),
        json!(n),
        format!("reaps={n} mediana_s={}", str_de(&mediana(&d))),
    )
}

pub fn c_zombis(c: &Value) -> (Value, Value, String) {
    let z = &c["zombis"];
    let reinicios = contador(z, "reinicios");
    (
        json!(contador(z, "total")),
        json!(reinicios),
        format!(
            "max={} reinicios={reinicios}",
            por_dia(&z["max_dia"], None).join(", ")
        ),
    )
}

pub fn c_wake(c: &Value) -> (Value, Value, String) {
    let w = &c["wakes"];
    let wakes = contador(w, "wakes");
    let las: Vec<String> = claves_ordenadas(&c["ack"])
        .iter()
        .map(|k| {
            format!(
                "{k}={:.0}s",
                c["ack"][k.as_str()]["mediana_s"].as_f64().unwrap_or(0.0)
            )
        })
        .collect();
    (
        json!(wakes),
        json!(wakes),
        format!(
            "wakes={wakes} lineas={} ({}); por-buzon: {}; otras: {}; bloqueados={}; ack-mediana-s: {}",
            contador(w, "lineas"),
            por_dia(&w["por_dia"], None).join(", "),
            lista_ordenada(&w["por_buzon"], None, "=", None).join(", "),
            lista_ordenada(&w["otras"], None, "=", None).join(", "),
            contador(&c["wbloq"], "total"),
            if las.is_empty() { "s/d".to_string() } else { las.join(", ") },
        ),
    )
}

pub fn c_ack(c: &Value) -> (Value, Value, String) {
    let vals: Vec<Value> = claves_ordenadas(&c["ack"])
        .iter()
        .map(|k| c["ack"][k.as_str()]["mediana_s"].clone())
        .collect();
    let m = mediana(&vals);
    let n = vals.len() as i64;
    (m.clone(), json!(n), format!("mediana_s={}", str_de(&m)))
}

pub fn c_wbloq(c: &Value) -> (Value, Value, String) {
    let v = c["wbloq"]["total"].clone();
    let n = v.as_i64().unwrap_or(0);
    (v.clone(), json!(n), format!("bloqueados={}", str_de(&v)))
}

pub fn c_merge_cola(c: &Value) -> (Value, Value, String) {
    let g = &c["gates"];
    let ev = c["gates_ev"].as_array().cloned().unwrap_or_default();
    let cor: Vec<&Value> = ev.iter().filter(|e| pulso::es_corrida_gate(e)).collect();
    let mut prs: Vec<String> = vec![];
    for e in &cor {
        if let Some(p) = e.get("pr").and_then(Value::as_i64).map(|p| p.to_string()) {
            if !prs.contains(&p) {
                prs.push(p);
            }
        }
    }
    let n = prs.len() as i64;
    (
        json!(n),
        json!(n),
        format!(
            "colas(pr nulo)={} mediana_s={}; suites-por-PR: {n} PRs, {} suites",
            contador(g, "cola_n"),
            str_de(&g["cola_mediana_s"]),
            cor.len(),
        ),
    )
}

pub fn c_politica(c: &Value) -> (Value, Value, String) {
    let g = &c["gates"];
    let (sr, n) = (contador(g, "sin_reporte"), contador(g, "n"));
    par(sr, n, format!("gates-sin-reporte={sr} de {n}"))
}

pub fn c_sin_question(c: &Value) -> (Value, Value, String) {
    let b = &c["bloq"];
    let n = contador(&b["por_regla"], "question");
    let dias = b["por_dia"].as_object().map_or(0, |m| m.len() as i64);
    par(n, dias, format!("question={n} en {dias} días"))
}

pub fn c_rojo_sin_fix(c: &Value) -> (Value, Value, String) {
    let ev = c["gates_ev"].as_array().cloned().unwrap_or_default();
    let f: Vec<&Value> = ev
        .iter()
        .filter(|e| e.get("etapa").and_then(Value::as_str) == Some("rojo-sin-fix"))
        .collect();
    let d = f
        .iter()
        .filter(|e| pulso::rojo_sin_fix_estado(e) == Some("detecta"))
        .count() as i64;
    let nd = f
        .iter()
        .filter(|e| pulso::rojo_sin_fix_estado(e) == Some("no-detecta"))
        .count() as i64;
    let n = f.len() as i64;
    (
        si_hay(n, d),
        json!(n),
        format!("detecta={d} no-detecta={nd} de {n}"),
    )
}

pub fn c_cola_rojos(c: &Value) -> (Value, Value, String) {
    let g = &c["gates"];
    let (cr, cn) = (contador(g, "cola_rojos"), contador(g, "cola_n"));
    par(cr, cn, format!("rojos-cola={cr} de {cn} colas (pr nulo)"))
}

pub fn c_gate_rapido(c: &Value) -> (Value, Value, String) {
    let ev = c["gates_ev"].as_array().cloned().unwrap_or_default();
    let r = ev
        .iter()
        .filter(|e| pulso::clase_gate(e) == "incremental")
        .count() as i64;
    let n = ev.len() as i64;
    (
        si_hay(n, r),
        json!(n),
        format!("incremental={r} de {n} corridas"),
    )
}

pub fn c_suite(c: &Value) -> (Value, Value, String) {
    let g = &c["gates"];
    let m = g["mediana_s"].clone();
    let n = g["n"].clone();
    let arboles = contador(g, "arboles");
    let flaky = if arboles > 0 {
        format!(
            "flaky: {} árboles con rojo y verde de {arboles}",
            contador(g, "arboles_mixtos")
        )
    } else {
        "flaky: CIEGO (las filas no traen el SHA del árbol)".to_string()
    };
    (
        m.clone(),
        n,
        format!(
            "mediana_s={} max_s={}; {flaky}",
            str_de(&m),
            str_de(&g["max_s"]),
        ),
    )
}

pub fn c_merge_al_dia(c: &Value) -> (Value, Value, String) {
    let ev = c["gates_ev"].as_array().cloned().unwrap_or_default();
    let f: Vec<&Value> = ev
        .iter()
        .filter(|e| {
            e.get("etapa").and_then(Value::as_str) == Some("main-post-merge")
                && e.get("sha")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
        })
        .collect();
    let n = f.len() as i64;
    (si_hay(n, n), json!(n), format!("merges={n}"))
}

fn rechazos<'a>(ev: &'a [Value], palabras: &[&str]) -> Vec<&'a Value> {
    ev.iter()
        .filter(|e| {
            let etapa = e.get("etapa").and_then(Value::as_str).unwrap_or("");
            let res = e.get("resultado").and_then(Value::as_str).unwrap_or("");
            let es = (etapa == "mergear" && res == "rechazo")
                || (etapa == "mergear-total" && res == "error");
            let motivo = e.get("motivo").and_then(Value::as_str).unwrap_or("");
            es && (palabras.is_empty() || palabras.iter().any(|p| motivo.contains(p)))
        })
        .collect()
}

pub fn c_candados(c: &Value) -> (Value, Value, String) {
    c_motivo(&["candados"], c)
}

pub fn c_motivo(palabras: &[&str], c: &Value) -> (Value, Value, String) {
    let ev = c["gates_ev"].as_array().cloned().unwrap_or_default();
    let todos = rechazos(&ev, &[]).len() as i64;
    let f = rechazos(&ev, palabras).len() as i64;
    (
        si_hay(f, f),
        json!(f),
        format!("{}={f} de {todos} rechazos de mergear", palabras.join("+")),
    )
}

/// Renders ordered pairs (`[[k, v], ...]`) as dict-style text.
fn py_dict(pares: &[Value]) -> String {
    let adentro: Vec<String> = pares
        .iter()
        .filter_map(|p| {
            let par = p.as_array()?;
            let k = par.first()?.as_str()?;
            Some(format!("'{k}': {}", str_de(par.get(1)?)))
        })
        .collect();
    format!("{{{}}}", adentro.join(", "))
}

/// Pair list at `campo` rendered as dict text, `-` when absent or empty.
fn texto_pares(e: &Value, campo: &str) -> String {
    match e.get(campo).and_then(Value::as_array) {
        Some(p) if !p.is_empty() => py_dict(p),
        _ => "-".to_string(),
    }
}

pub fn c_cierre(c: &Value) -> (Value, Value, String) {
    let e = &c["entregas"];
    let total = contador(e, "total");
    (
        json!(total),
        json!(total),
        format!(
            "recibos={total} status={} despliegue={} con-pr={}",
            texto_pares(e, "por_status"),
            texto_pares(e, "por_despliegue"),
            contador(e, "con_pr"),
        ),
    )
}

pub fn c_tasa_devoluciones(c: &Value) -> (Value, Value, String) {
    let ev = c["gates_ev"].as_array().cloned().unwrap_or_default();
    let ent = ev
        .iter()
        .filter(|e| e.get("etapa").and_then(Value::as_str) == Some("entrega"))
        .count() as i64;
    let d = ev
        .iter()
        .filter(|e| pulso::causa_devolucion(e, &[], &[], 0.0, 0.0).is_some())
        .count() as i64;
    let t = if ent > 0 {
        Value::from(((d as f64) / (ent as f64) * 1000.0).round_ties_even() / 1000.0)
    } else {
        Value::Null
    };
    (
        t.clone(),
        json!(ent),
        format!("tasa={} devoluciones={d} de {ent} entregas", str_de(&t)),
    )
}

pub fn c_lead_time(c: &Value) -> (Value, Value, String) {
    let ev = c["gates_ev"].as_array().cloned().unwrap_or_default();
    let mut ini: Map<String, Value> = Map::new();
    let mut fin: Map<String, Value> = Map::new();
    for e in &ev {
        let p = e
            .get("ticket")
            .or_else(|| e.get("id"))
            .or_else(|| e.get("sha"));
        let p = p.and_then(Value::as_str).map(str::to_string);
        let t = epoch_valor(&e["inicio"]);
        if let (Some(p), Some(t)) = (p, t) {
            match e.get("etapa").and_then(Value::as_str) {
                Some("entrega") => {
                    ini.entry(p).or_insert(json!(t));
                }
                Some("main-post-merge") => {
                    fin.entry(p).or_insert(json!(t));
                }
                _ => {}
            }
        }
    }
    let mut laps: Vec<f64> = vec![];
    for (p, t0) in &ini {
        if let (Some(t0), Some(t1)) = (t0.as_f64(), fin.get(p).and_then(Value::as_f64)) {
            if t1 >= t0 {
                laps.push(t1 - t0);
            }
        }
    }
    let n = laps.len() as i64;
    let m = pulso::mediana_f64(laps).map_or(Value::Null, Value::from);
    (
        m.clone(),
        json!(n),
        format!("mediana_s={} de {n} pedidos", str_de(&m)),
    )
}

/// Float ages at `c[campo]`, skipping non-numeric entries.
fn edades(c: &Value, campo: &str) -> Vec<f64> {
    c[campo]
        .as_array()
        .map(|v| v.iter().filter_map(flotante).collect())
        .unwrap_or_default()
}

pub fn c_espera(c: &Value) -> (Value, Value, String) {
    let mut ordenada = edades(c, "espera_edades");
    ordenada.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p50 = pulso::mediana_f64(ordenada.clone()).unwrap_or(0.0);
    let maxh = ordenada.last().copied().unwrap_or(0.0);
    let n = ordenada.len() as i64;
    (
        json!(p50),
        json!(n),
        format!("p50={p50:.1}h max={maxh:.1}h de {n} pendientes"),
    )
}

pub fn c_lanzamientos_bloqueados(c: &Value) -> (Value, Value, String) {
    let edades = edades(c, "bloqueo_edades");
    let n = edades.len() as i64;
    let maxh = edades.iter().copied().fold(0.0f64, f64::max);
    (
        json!(n),
        json!(n),
        format!("bloqueados={n} mas-viejo={maxh:.1}h"),
    )
}
