//! Gasto por pedido del dev (RUST-84C): filas y tabla agregada.
//!
//! El puente reúne pedidos del log, lee cada sesión por el puerto y llama a
//! `dev-filas` con `{pedido, detalle, resultado, motivo}`; el detalle por
//! pedido lo escribe el puente. Una fila sin detalle observable sale
//! «sin datos», nunca con ceros.

use super::formato::{celda, dev_num_val, entero, py_porciento, py_redondea1, py_verdadero, stat};
use serde_json::{json, Map, Value};

/// Nombre canónico: el `bash` de opencode es el `shell` del reporte.
fn herramienta(nombre: Option<&str>) -> String {
    match nombre {
        Some("bash") => "shell".to_string(),
        Some(n) if !n.is_empty() => n.to_string(),
        _ => "desconocida".to_string(),
    }
}

fn es_test(nombre: &str, detalle: &Value) -> bool {
    nombre == "shell"
        && detalle
            .get("comando")
            .and_then(Value::as_str)
            .is_some_and(|c| c.contains("unittest") || c.contains("pytest") || c.contains("gate"))
}

/// Fila del pedido desde el detalle del puerto (pura, sin E/S).
pub(crate) fn fila(pedido: &Value, detalle: &Value, resultado: &str) -> Value {
    let turnos: Vec<Value> = detalle
        .get("turnos")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let n = turnos.len() as i64;
    let ctx: Vec<Value> = turnos
        .iter()
        .map(|t| t.get("contexto").cloned().unwrap_or(Value::Null))
        .collect();
    let ctx_enteros: Vec<Value> = ctx
        .iter()
        .filter(|v| entero(v).is_some())
        .cloned()
        .collect();
    let (primero, p50, max, ultimo) = if ctx_enteros.is_empty() {
        (Value::Null, Value::Null, Value::Null, Value::Null)
    } else {
        let (m, _) = stat(&ctx_enteros);
        (
            ctx_enteros.first().cloned().unwrap_or(Value::Null),
            dev_num_val(m),
            ctx_enteros
                .iter()
                .filter_map(entero)
                .max()
                .map(Value::from)
                .unwrap_or(Value::Null),
            ctx_enteros.last().cloned().unwrap_or(Value::Null),
        )
    };
    let toks = ["entrada", "cache", "salida", "razonamiento"];
    let fila_tots = detalle.get("totales").unwrap_or(&Value::Null);
    let totales = if toks.iter().all(|c| entero(&fila_tots[c]).is_some()) {
        toks.iter()
            .map(|c| (c.to_string(), fila_tots[c].clone()))
            .collect::<Map<_, _>>()
    } else {
        toks.iter()
            .map(|c| {
                let s: i64 = turnos
                    .iter()
                    .map(|t| t.get(c).and_then(Value::as_i64).unwrap_or(0))
                    .sum();
                (c.to_string(), json!(s))
            })
            .collect::<Map<_, _>>()
    };
    let dur = if n > 0 {
        let fin = turnos.last().and_then(|t| t.get("fin_ms")).and_then(entero);
        let ini = turnos
            .first()
            .and_then(|t| t.get("inicio_ms"))
            .and_then(entero);
        match (fin, ini) {
            (Some(f), Some(i)) => Value::from((0.0f64).max((f - i) as f64 / 1000.0)),
            _ => Value::Null,
        }
    } else {
        Value::Null
    };
    let mut herr: Map<String, Value> = Map::new();
    let (mut tests, mut reads) = (0i64, 0i64);
    let (mut bytes_tests, mut bytes_reads) = (0i64, 0i64);
    let mut vistos: Vec<String> = vec![];
    let mut repetidos: Vec<String> = vec![];
    let mut turnos_relectura = 0i64;
    let mut costo = [0i64, 0i64, 0i64, 0i64];
    for t in &turnos {
        let k = t.get("k").and_then(Value::as_i64).unwrap_or(0);
        let peso = 0i64.max(n - k);
        let mut relee = false;
        let hs: Vec<Value> = t
            .get("herramientas")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for h in &hs {
            let nombre = herramienta(h.get("herramienta").and_then(Value::as_str));
            let b = h.get("bytes").and_then(Value::as_i64).unwrap_or(0);
            let g = herr
                .entry(nombre.clone())
                .or_insert(json!({"llamadas": 0, "bytes": 0}));
            g["llamadas"] = json!(g["llamadas"].as_i64().unwrap_or(0) + 1);
            g["bytes"] = json!(g["bytes"].as_i64().unwrap_or(0) + b);
            let detalle = h.get("detalle").unwrap_or(&Value::Null);
            let es_t = es_test(&nombre, detalle);
            let archivo = detalle
                .get("archivo")
                .and_then(Value::as_str)
                .map(str::to_string);
            let es_r = nombre == "read"
                && detalle.get("sin_rango").is_some_and(py_verdadero)
                && archivo.is_some();
            let fuente = if es_t {
                tests += 1;
                bytes_tests += b;
                2
            } else if es_r {
                reads += 1;
                bytes_reads += b;
                if let Some(a) = archivo {
                    if vistos.contains(&a) {
                        if !repetidos.contains(&a) {
                            repetidos.push(a.clone());
                        }
                        relee = true;
                    }
                    vistos.push(a);
                }
                1
            } else {
                3
            };
            let c = b * peso;
            costo[0] += c;
            costo[fuente] += c;
        }
        if relee {
            turnos_relectura += 1;
        }
    }
    for g in herr.values_mut() {
        let llamadas = g["llamadas"].as_i64().unwrap_or(0);
        let bytes = g["bytes"].as_i64().unwrap_or(0) as f64;
        g["promedio"] = if llamadas > 0 {
            Value::from(
                py_redondea1(bytes / llamadas as f64)
                    .parse::<f64>()
                    .unwrap_or(0.0),
            )
        } else {
            Value::from(0)
        };
    }
    repetidos.sort();
    json!({
        "pedido": pedido.get("id").cloned().unwrap_or(Value::Null),
        "ticket": pedido.get("ticket").cloned().unwrap_or(Value::Null),
        "pm": pedido.get("pm").cloned().unwrap_or(Value::Null),
        "harness": pedido.get("harness").cloned().unwrap_or(Value::Null),
        "resultado": resultado, "estado": "ok",
        "turnos": n, "duracion_s": dur,
        "contexto": {"primero": primero, "p50": p50, "max": max, "ultimo": ultimo},
        "tokens": totales, "compactaciones": detalle.get("compactaciones").cloned().unwrap_or(Value::from(0)),
        "herramientas": herr,
        "tests": {"corridas": tests, "bytes": bytes_tests},
        "read_completo": {"llamadas": reads, "bytes": bytes_reads},
        "relecturas": {"turnos": turnos_relectura, "archivos": repetidos},
        "costo": {"total": costo[0], "read": costo[1], "tests": costo[2], "resto": costo[3]},
    })
}

/// Fila honesta sin números: el harness no tiene lector o no se observa.
pub(crate) fn sin_datos(pedido: &Value, resultado: &str, motivo: &str) -> Value {
    json!({
        "pedido": pedido.get("id").cloned().unwrap_or(Value::Null),
        "ticket": pedido.get("ticket").cloned().unwrap_or(Value::Null),
        "pm": pedido.get("pm").cloned().unwrap_or(Value::Null),
        "harness": pedido.get("harness").cloned().unwrap_or(Value::Null),
        "resultado": resultado, "estado": "sin datos", "motivo": motivo,
        "turnos": Value::Null, "duracion_s": Value::Null,
        "contexto": {"primero": Value::Null, "p50": Value::Null, "max": Value::Null, "ultimo": Value::Null},
        "tokens": {"entrada": Value::Null, "cache": Value::Null, "salida": Value::Null, "razonamiento": Value::Null},
        "compactaciones": Value::Null, "herramientas": {},
        "tests": {"corridas": Value::Null, "bytes": Value::Null},
        "read_completo": {"llamadas": Value::Null, "bytes": Value::Null},
        "relecturas": {"turnos": Value::Null, "archivos": []},
        "costo": {"total": Value::Null, "read": Value::Null, "tests": Value::Null, "resto": Value::Null},
    })
}

/// Lote de filas para el op `dev-filas`.
pub(crate) fn filas(pedidos: &[Value]) -> Vec<Value> {
    pedidos
        .iter()
        .map(|p| {
            let pedido = p.get("pedido").unwrap_or(&Value::Null);
            let detalle = p.get("detalle").unwrap_or(&Value::Null);
            let res = p
                .get("resultado")
                .and_then(Value::as_str)
                .unwrap_or("en curso");
            if detalle.is_null() {
                sin_datos(
                    pedido,
                    res,
                    p.get("motivo")
                        .and_then(Value::as_str)
                        .unwrap_or("harness sin lector"),
                )
            } else {
                fila(pedido, detalle, res)
            }
        })
        .collect()
}

/// Agregada en pantalla: p50/p90 por métrica + top 10 por costo (≤2 KB).
pub(crate) fn tabla(
    filas: Vec<Value>,
    gestion: &str,
    ruta_detalle: &str,
    desde: Option<&str>,
) -> String {
    let ok: Vec<&Value> = filas
        .iter()
        .filter(|f| f.get("estado").and_then(Value::as_str) == Some("ok"))
        .collect();
    let mut cab = format!(
        "devs {gestion}: n={} sin-datos={}",
        filas.len(),
        filas.len() - ok.len()
    );
    if let Some(d) = desde {
        cab.push_str(&format!(" desde={d}"));
    }
    if ok.is_empty() {
        return format!("{cab}\nsin pedidos con datos.\n");
    }
    let med = |vs: &[Value]| celda(&dev_num_val(stat(vs).0));
    let p90v = |vs: &[Value]| celda(&dev_num_val(stat(vs).1));
    let num = |f: &Value, k: &str| f.get(k).cloned().unwrap_or(Value::Null);
    let turnos: Vec<Value> = ok.iter().map(|f| num(f, "turnos")).collect();
    let durs: Vec<Value> = ok
        .iter()
        .map(|f| num(f, "duracion_s"))
        .filter(|v| !v.is_null())
        .collect();
    let ctx: Vec<Value> = ok
        .iter()
        .map(|f| f["contexto"]["ultimo"].clone())
        .filter(|v| !v.is_null())
        .collect();
    let mut toks = [0i64; 4];
    for (i, c) in ["entrada", "cache", "salida", "razonamiento"]
        .iter()
        .enumerate()
    {
        toks[i] = ok
            .iter()
            .map(|f| f["tokens"][c].as_i64().unwrap_or(0))
            .sum();
    }
    let mut costo = [0i64; 4];
    for (i, c) in ["total", "read", "tests", "resto"].iter().enumerate() {
        costo[i] = ok.iter().map(|f| f["costo"][c].as_i64().unwrap_or(0)).sum();
    }
    let relee: i64 = ok
        .iter()
        .map(|f| f["relecturas"]["turnos"].as_i64().unwrap_or(0))
        .sum();
    let ped_relee = ok
        .iter()
        .filter(|f| f["relecturas"]["turnos"].as_i64().unwrap_or(0) > 0)
        .count();
    let pct = |v: i64| {
        if costo[0] > 0 {
            format!("{}%", py_porciento(v as f64, costo[0] as f64))
        } else {
            "s/d".to_string()
        }
    };
    let mut lineas = vec![
        cab,
        format!(
            "turnos p50={} p90={} | dur_s p50={} p90={}",
            med(&turnos),
            p90v(&turnos),
            med(&durs),
            p90v(&durs)
        ),
        format!(
            "ctx_ult p50={} p90={} | tok ent={} cache={} sal={} raz={}",
            med(&ctx),
            p90v(&ctx),
            toks[0],
            toks[1],
            toks[2],
            toks[3]
        ),
        format!(
            "costo={} (read {} tests {} resto {}) | relectura {relee}t en {ped_relee}p",
            costo[0],
            pct(costo[1]),
            pct(costo[2]),
            pct(costo[3])
        ),
        "top:".to_string(),
    ];
    let mut top: Vec<&&Value> = ok.iter().collect();
    top.sort_by(|a, b| {
        b["costo"]["total"]
            .as_i64()
            .unwrap_or(0)
            .cmp(&a["costo"]["total"].as_i64().unwrap_or(0))
    });
    top.truncate(10);
    let mut top_lineas: Vec<String> = top
        .iter()
        .map(|f| {
            format!(
                "{} {}",
                f["ticket"].as_str().unwrap_or(""),
                f["costo"]["total"].as_i64().unwrap_or(0)
            )
        })
        .collect();
    let cuenta = |xs: &[String]| xs.iter().map(|s| s.chars().count()).sum::<usize>();
    while cuenta(&lineas) + cuenta(&top_lineas) + ruta_detalle.chars().count() > 2048 - 64
        && !top_lineas.is_empty()
    {
        top_lineas.pop();
    }
    lineas.extend(top_lineas);
    lineas.push(format!("detalle: {ruta_detalle}"));
    lineas.join("\n") + "\n"
}
