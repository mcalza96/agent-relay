//! Indicadores de `observa` (RUST-84C): la tabla y el snapshot sobre el drenado.
//!
//! El puente Python reúne cada fuente una vez (`_contexto`) y llama al op
//! `indicadores` con el contexto ya drenado más las edades precalculadas y
//! el mapa de registros presentes. Toda decisión vive acá; el puente solo
//! lee archivos y renderiza el encabezado.

use super::formato::{dia_de, epoch_valor, flotante, mediana};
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

/// `observa_bloqueos` ya drenado por el puente; acá solo el cálculo 1.
pub(crate) fn c_segundo_plano(c: &Value) -> (Value, Value, String) {
    let b = &c["bloq"];
    let sp = b["segundo_plano"].as_i64().unwrap_or(0);
    let solo = b["solo_lectura"].as_i64().unwrap_or(0);
    let inbox = b["inbox_read"].as_i64().unwrap_or(0);
    let mut dias: Vec<String> = vec![];
    if let Value::Object(por) = &b["por_dia"] {
        let mut claves: Vec<&String> = por.keys().collect();
        claves.sort();
        for d in claves {
            dias.push(format!(
                "{}: {}",
                d,
                por[d]["segundo_plano"].as_i64().unwrap_or(0)
            ));
        }
    }
    (
        json!(sp),
        json!(sp),
        format!(
            "bloqueos={sp} ({}); solo-lectura={solo} inbox.py={inbox} (candidatos a falso positivo)",
            dias.join(", ")
        ),
    )
}

/// Cálculo 2: otras reglas del guard.
pub(crate) fn c_guard_otras(c: &Value) -> (Value, Value, String) {
    let b = &c["bloq"];
    let por = b["por_regla"].as_object();
    let mut reglas: Vec<String> = vec![];
    let mut suma = 0i64;
    if let Some(por) = por {
        let mut claves: Vec<&String> = por
            .keys()
            .filter(|k| k.as_str() != "segundo-plano")
            .collect();
        claves.sort();
        for r in claves {
            reglas.push(format!("{r}={}", por[r].as_i64().unwrap_or(0)));
            suma += por[r].as_i64().unwrap_or(0);
        }
    }
    let np = b["no_parsean"].as_i64().unwrap_or(0);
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

fn es_rojo(f: &Value) -> bool {
    crate::pulso::es_rojo_real(f)
}

fn clase_gate(f: &Value) -> &'static str {
    crate::pulso::clase_gate(f)
}

fn es_corrida(f: &Value) -> bool {
    crate::pulso::es_corrida_gate(f)
}

fn sin_fix_estado(f: &Value) -> Option<&'static str> {
    crate::pulso::rojo_sin_fix_estado(f)
}

fn causa_devolucion(f: &Value) -> Option<&'static str> {
    crate::pulso::causa_devolucion(f, &[], &[], 0.0, 0.0)
}

/// `gates_resumen`: rojos reales, top de tests, mixtos por árbol.
pub fn gates_resumen(filas: &[Value]) -> Value {
    let rojos: Vec<&Value> = filas.iter().filter(|f| es_rojo(f)).collect();
    let mut top: Vec<(String, i64, usize)> = vec![];
    let mut sin = 0i64;
    for f in &rojos {
        match f.get("fallos").and_then(Value::as_array) {
            Some(fs) if !fs.is_empty() => {
                for t in fs {
                    let crudo = match t {
                        Value::String(s) => s.clone(),
                        otro => otro.to_string(),
                    };
                    let nombre: String = crudo.chars().take(160).collect();
                    if let Some(e) = top.iter_mut().find(|(n, _, _)| *n == nombre) {
                        e.1 += 1;
                    } else {
                        let idx = top.len();
                        top.push((nombre, 1, idx));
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
            .and_then(Value::as_str)
            .map(str::to_string);
        if let Some(a) = arbol {
            let g = arboles.entry(a).or_insert(json!({"ok": 0, "rojo": 0}));
            if es_rojo(f) {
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

fn numericos(filas: &[Value], clave: &str) -> Vec<Value> {
    let mut d: Vec<Value> = filas
        .iter()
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

/// `observa_gates`: volumen, duración, rojos, cola y avisos.
///
/// Las duraciones conservan el tipo como `statistics.median`/`max` de
/// Python: la mediana de conteo impar es el elemento original, el máximo
/// también; solo el promedio de dos valores sale flotante.
pub fn observa_gates(filas: &[Value]) -> Value {
    let resumen = gates_resumen(filas);
    let durs = numericos(filas, "duracion_s");
    let cola: Vec<&Value> = filas
        .iter()
        .filter(|f| f.get("pr").is_none_or(Value::is_null))
        .collect();
    let cola_durs = numericos(
        &cola.iter().map(|v| (*v).clone()).collect::<Vec<_>>(),
        "duracion_s",
    );
    let mut por_dia: Map<String, Value> = Map::new();
    for f in filas {
        let dia = dia_de(f.get("inicio").and_then(Value::as_str));
        por_dia.insert(
            dia.clone(),
            json!(por_dia.get(&dia).and_then(Value::as_i64).unwrap_or(0) + 1),
        );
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
    let mediana_s = if durs.is_empty() {
        Value::Null
    } else {
        mediana(&durs)
    };
    let max_s = durs.last().cloned().unwrap_or(Value::Null);
    let cola_med = if cola_durs.is_empty() {
        Value::Null
    } else {
        mediana(&cola_durs)
    };
    json!({
        "n": filas.len(), "ok": filas.iter().filter(|f| f.get("resultado").and_then(Value::as_str) == Some("ok")).count(),
        "rojos": resumen["rojos"], "mediana_s": mediana_s,
        "max_s": max_s,
        "cola_n": cola.len(),
        "cola_rojos": cola.iter().filter(|f| es_rojo(f)).count(),
        "cola_mediana_s": cola_med,
        "sin_reporte": sin_rep, "por_dia": por_dia,
        "sin_fallos": resumen["sin_fallos"], "top_fallos": resumen["top_fallos"],
        "arboles_mixtos": resumen["arboles_mixtos"], "arboles": resumen["arboles"],
    })
}

/// Cálculo 3: volumen y caché del gate.
pub(crate) fn c_gate(c: &Value) -> (Value, Value, String) {
    let g = &c["gates"];
    let n = g["n"].as_i64().unwrap_or(0);
    let ev = c["gates_ev"].as_array().cloned().unwrap_or_default();
    let cache = ev.iter().filter(|e| clase_gate(e) == "cache").count() as i64;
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
            g["rojos"].as_i64().unwrap_or(0),
            g["sin_fallos"].as_i64().unwrap_or(0),
            if top.is_empty() {
                "-".to_string()
            } else {
                top.join(", ")
            },
        ),
    )
}

/// Clave derivada del resumen de gates (misma fila, sin segunda lista).
pub(crate) fn c_campo(nombre: &str, c: &Value) -> (Value, Value, String) {
    let g = &c["gates"];
    let v = g[nombre].clone();
    let n = g["n"].clone();
    (v.clone(), n, format!("{nombre}={}", str_de(&v)))
}

pub(crate) fn c_vigilante(c: &Value) -> (Value, Value, String) {
    let v = &c["vig"];
    let d = v["destrabes"].as_i64().unwrap_or(0);
    let it = v["interrupciones"].as_i64().unwrap_or(0);
    let mut dias: Vec<String> = vec![];
    if let Value::Object(por) = &v["por_dia"] {
        let mut claves: Vec<&String> = por.keys().collect();
        claves.sort();
        for k in claves {
            dias.push(format!("{k}: {}", por[k].as_i64().unwrap_or(0)));
        }
    }
    (
        json!(d),
        json!(d + it),
        format!("destrabes={d} interrupciones={it} ({})", dias.join(", ")),
    )
}

pub(crate) fn c_reap(c: &Value) -> (Value, Value, String) {
    let d = numericos(
        &c["reap_ev"].as_array().cloned().unwrap_or_default(),
        "duracion_s",
    );
    let n = c["reap_ev"].as_array().map(|v| v.len() as i64).unwrap_or(0);
    (
        json!(n),
        json!(n),
        format!(
            "reaps={n} mediana_s={}",
            if d.is_empty() {
                "None".to_string()
            } else {
                str_de(&mediana(&d))
            }
        ),
    )
}

pub(crate) fn c_zombis(c: &Value) -> (Value, Value, String) {
    let z = &c["zombis"];
    let total = z["total"].as_i64().unwrap_or(0);
    let reinicios = z["reinicios"].as_i64().unwrap_or(0);
    let mut dias: Vec<String> = vec![];
    if let Value::Object(m) = &z["max_dia"] {
        let mut claves: Vec<&String> = m.keys().collect();
        claves.sort();
        for k in claves {
            dias.push(format!("{k}: {}", m[k].as_i64().unwrap_or(0)));
        }
    }
    (
        json!(total),
        json!(reinicios),
        format!("max={} reinicios={reinicios}", dias.join(", ")),
    )
}

pub(crate) fn c_wake(c: &Value) -> (Value, Value, String) {
    let w = &c["wakes"];
    let wakes = w["wakes"].as_i64().unwrap_or(0);
    let lineas = w["lineas"].as_i64().unwrap_or(0);
    let junta = |v: &Value| -> String {
        match v.as_object() {
            Some(m) => {
                let mut ks: Vec<&String> = m.keys().collect();
                ks.sort();
                ks.iter()
                    .map(|k| format!("{k}={}", m[*k].as_i64().unwrap_or(0)))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
            None => String::new(),
        }
    };
    let mut dias: Vec<String> = vec![];
    if let Value::Object(por) = &w["por_dia"] {
        let mut ks: Vec<&String> = por.keys().collect();
        ks.sort();
        for k in ks {
            dias.push(format!("{k}: {}", por[k].as_i64().unwrap_or(0)));
        }
    }
    let mut las: Vec<String> = vec![];
    if let Some(a) = c["ack"].as_object() {
        let mut ks: Vec<&String> = a.keys().collect();
        ks.sort();
        for k in ks {
            las.push(format!(
                "{k}={:.0}s",
                a[k.as_str()]["mediana_s"].as_f64().unwrap_or(0.0)
            ));
        }
    }
    let b = &c["wbloq"];
    let bloqueados = if b.is_null() {
        0
    } else {
        b["total"].as_i64().unwrap_or(0)
    };
    (
        json!(wakes),
        json!(wakes),
        format!(
            "wakes={wakes} lineas={lineas} ({}); por-buzon: {}; otras: {}; bloqueados={bloqueados}; ack-mediana-s: {}",
            dias.join(", "),
            junta(&w["por_buzon"]),
            junta(&w["otras"]),
            if las.is_empty() { "s/d".to_string() } else { las.join(", ") },
        ),
    )
}

pub(crate) fn c_ack(c: &Value) -> (Value, Value, String) {
    let vals: Vec<Value> = match c["ack"].as_object() {
        Some(m) => {
            let mut ks: Vec<&String> = m.keys().collect();
            ks.sort();
            ks.iter().map(|k| m[*k]["mediana_s"].clone()).collect()
        }
        None => vec![],
    };
    let m = if vals.is_empty() {
        Value::Null
    } else {
        mediana(&vals)
    };
    let n = vals.len() as i64;
    (m.clone(), json!(n), format!("mediana_s={}", str_de(&m)))
}

pub(crate) fn c_wbloq(c: &Value) -> (Value, Value, String) {
    let w = &c["wbloq"];
    let v = if w.is_null() {
        Value::Null
    } else {
        w["total"].clone()
    };
    let n = v.as_i64().unwrap_or(0);
    (v.clone(), json!(n), format!("bloqueados={}", str_de(&v)))
}

fn corridas_gate(filas: &[Value]) -> Vec<&Value> {
    filas.iter().filter(|f| es_corrida(f)).collect()
}

pub(crate) fn c_merge_cola(c: &Value) -> (Value, Value, String) {
    let g = &c["gates"];
    let ev = c["gates_ev"].as_array().cloned().unwrap_or_default();
    let cor = corridas_gate(&ev);
    let mut prs: Vec<String> = vec![];
    for e in &cor {
        if let Some(p) = e.get("pr").and_then(|p| p.as_i64()) {
            let s = p.to_string();
            if !prs.contains(&s) {
                prs.push(s);
            }
        }
    }
    let n = prs.len() as i64;
    (
        json!(n),
        json!(n),
        format!(
            "colas(pr nulo)={} mediana_s={}; suites-por-PR: {n} PRs, {} suites",
            g["cola_n"].as_i64().unwrap_or(0),
            str_de(&g["cola_mediana_s"]),
            cor.len(),
        ),
    )
}

pub(crate) fn c_politica(c: &Value) -> (Value, Value, String) {
    let g = &c["gates"];
    let sr = g["sin_reporte"].as_i64().unwrap_or(0);
    let n = g["n"].as_i64().unwrap_or(0);
    (
        json!(sr),
        json!(n),
        format!("gates-sin-reporte={sr} de {n}"),
    )
}

pub(crate) fn c_sin_question(c: &Value) -> (Value, Value, String) {
    let b = &c["bloq"];
    let n = b["por_regla"]["question"].as_i64().unwrap_or(0);
    let dias = b["por_dia"]
        .as_object()
        .map(|m| m.len() as i64)
        .unwrap_or(0);
    (
        json!(n),
        json!(dias),
        format!("question={n} en {dias} días"),
    )
}

pub(crate) fn c_rojo_sin_fix(c: &Value) -> (Value, Value, String) {
    let ev = c["gates_ev"].as_array().cloned().unwrap_or_default();
    let f: Vec<&Value> = ev
        .iter()
        .filter(|e| e.get("etapa").and_then(Value::as_str) == Some("rojo-sin-fix"))
        .collect();
    let d = f
        .iter()
        .filter(|e| sin_fix_estado(e) == Some("detecta"))
        .count() as i64;
    let nd = f
        .iter()
        .filter(|e| sin_fix_estado(e) == Some("no-detecta"))
        .count() as i64;
    let n = f.len() as i64;
    (
        if n > 0 { json!(d) } else { Value::Null },
        json!(n),
        format!("detecta={d} no-detecta={nd} de {n}"),
    )
}

pub(crate) fn c_cola_rojos(c: &Value) -> (Value, Value, String) {
    let g = &c["gates"];
    let cr = g["cola_rojos"].as_i64().unwrap_or(0);
    let cn = g["cola_n"].as_i64().unwrap_or(0);
    (
        json!(cr),
        json!(cn),
        format!("rojos-cola={cr} de {cn} colas (pr nulo)"),
    )
}

pub(crate) fn c_gate_rapido(c: &Value) -> (Value, Value, String) {
    let ev = c["gates_ev"].as_array().cloned().unwrap_or_default();
    let r = ev.iter().filter(|e| clase_gate(e) == "incremental").count() as i64;
    let n = ev.len() as i64;
    (
        if n > 0 { json!(r) } else { Value::Null },
        json!(n),
        format!("incremental={r} de {n} corridas"),
    )
}

pub(crate) fn c_suite(c: &Value) -> (Value, Value, String) {
    let g = &c["gates"];
    let m = g["mediana_s"].clone();
    let n = g["n"].clone();
    let arboles = g["arboles"].as_i64().unwrap_or(0);
    let flaky = if arboles > 0 {
        format!(
            "flaky: {} árboles con rojo y verde de {arboles}",
            g["arboles_mixtos"].as_i64().unwrap_or(0)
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

pub(crate) fn c_merge_al_dia(c: &Value) -> (Value, Value, String) {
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
    (
        if n > 0 { json!(n) } else { Value::Null },
        json!(n),
        format!("merges={n}"),
    )
}

fn rechazos<'a>(ev: &'a [Value], palabras: &[&str]) -> Vec<&'a Value> {
    ev.iter()
        .filter(|e| {
            let etapa = e.get("etapa").and_then(Value::as_str).unwrap_or("");
            let res = e.get("resultado").and_then(Value::as_str).unwrap_or("");
            let es = (etapa == "mergear" && res == "rechazo")
                || (etapa == "mergear-total" && res == "error");
            es && (palabras.is_empty()
                || palabras.iter().any(|p| {
                    e.get("motivo")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .contains(p)
                }))
        })
        .collect()
}

pub(crate) fn c_candados(c: &Value) -> (Value, Value, String) {
    let ev = c["gates_ev"].as_array().cloned().unwrap_or_default();
    let todos = rechazos(&ev, &[]).len() as i64;
    let f = rechazos(&ev, &["candados"]).len() as i64;
    (
        if f > 0 { json!(f) } else { Value::Null },
        json!(f),
        format!("candados={f} de {todos} rechazos de mergear"),
    )
}

pub(crate) fn c_motivo(palabras: &[&str], c: &Value) -> (Value, Value, String) {
    let ev = c["gates_ev"].as_array().cloned().unwrap_or_default();
    let todos = rechazos(&ev, &[]).len() as i64;
    let f = rechazos(&ev, palabras).len() as i64;
    (
        if f > 0 { json!(f) } else { Value::Null },
        json!(f),
        format!("{}={f} de {todos} rechazos de mergear", palabras.join("+")),
    )
}

/// `str(dict)` de Python sobre pares ordenados (`[[k, v], ...]`).
///
/// Los objetos JSON no conservan orden: el puente pasa los conteos como
/// lista de pares en orden de primera vista y el snapshot los vuelve
/// objeto (la igualdad de `Value` no depende del orden).
fn py_dict(pares: &[Value]) -> String {
    let adentro: Vec<String> = pares
        .iter()
        .filter_map(|p| {
            let par = p.as_array()?;
            let k = par.first()?.as_str()?;
            let v = par.get(1)?;
            Some(format!("'{k}': {}", str_de(v)))
        })
        .collect();
    format!("{{{}}}", adentro.join(", "))
}

pub(crate) fn c_cierre(c: &Value) -> (Value, Value, String) {
    let e = &c["entregas"];
    let total = e["total"].as_i64().unwrap_or(0);
    let status = e
        .get("por_status")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let despliegue = e
        .get("por_despliegue")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    (
        json!(total),
        json!(total),
        format!(
            "recibos={total} status={} despliegue={} con-pr={}",
            if status.is_empty() {
                "-".to_string()
            } else {
                py_dict(&status)
            },
            if despliegue.is_empty() {
                "-".to_string()
            } else {
                py_dict(&despliegue)
            },
            e["con_pr"].as_i64().unwrap_or(0),
        ),
    )
}

pub(crate) fn c_tasa_devoluciones(c: &Value) -> (Value, Value, String) {
    let ev = c["gates_ev"].as_array().cloned().unwrap_or_default();
    let ent = ev
        .iter()
        .filter(|e| e.get("etapa").and_then(Value::as_str) == Some("entrega"))
        .count() as i64;
    let d = ev.iter().filter(|e| causa_devolucion(e).is_some()).count() as i64;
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

pub(crate) fn c_lead_time(c: &Value) -> (Value, Value, String) {
    let ev = c["gates_ev"].as_array().cloned().unwrap_or_default();
    let mut ini: Map<String, Value> = Map::new();
    let mut fin: Map<String, Value> = Map::new();
    for e in &ev {
        let p = e
            .get("ticket")
            .or_else(|| e.get("id"))
            .or_else(|| e.get("sha"))
            .and_then(Value::as_str)
            .map(str::to_string);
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
    laps.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let m = if laps.is_empty() {
        Value::Null
    } else if laps.len() % 2 == 1 {
        Value::from(laps[laps.len() / 2])
    } else {
        Value::from((laps[laps.len() / 2 - 1] + laps[laps.len() / 2]) / 2.0)
    };
    let n = laps.len() as i64;
    (
        m.clone(),
        json!(n),
        format!("mediana_s={} de {n} pedidos", str_de(&m)),
    )
}

pub(crate) fn c_espera(c: &Value) -> (Value, Value, String) {
    let edades: Vec<f64> = c["espera_edades"]
        .as_array()
        .map(|v| v.iter().filter_map(flotante).collect())
        .unwrap_or_default();
    let ordenada = {
        let mut o = edades.clone();
        o.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        o
    };
    let p50 = if ordenada.is_empty() {
        0.0
    } else if ordenada.len() % 2 == 1 {
        ordenada[ordenada.len() / 2]
    } else {
        (ordenada[ordenada.len() / 2 - 1] + ordenada[ordenada.len() / 2]) / 2.0
    };
    let maxh = ordenada.last().copied().unwrap_or(0.0);
    let n = ordenada.len() as i64;
    (
        json!(p50),
        json!(n),
        format!("p50={p50:.1}h max={maxh:.1}h de {n} pendientes"),
    )
}

pub(crate) fn c_lanzamientos_bloqueados(c: &Value) -> (Value, Value, String) {
    let edades: Vec<f64> = c["bloqueo_edades"]
        .as_array()
        .map(|v| v.iter().filter_map(flotante).collect())
        .unwrap_or_default();
    let n = edades.len() as i64;
    let maxh = edades.iter().copied().fold(0.0f64, f64::max);
    (
        json!(n),
        json!(n),
        format!("bloqueados={n} mas-viejo={maxh:.1}h"),
    )
}
