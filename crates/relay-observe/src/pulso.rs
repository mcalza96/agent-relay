//! Pulse derivation over drained inputs (RUST-81).
//!
//! Gathering (log cursors, mailbox, receipts, gate queue, ports, git) stays
//! in the drained gathering; every decision over the drained events lives
//! here. The single entry point is [`foto`], which takes one JSON payload
//! with explicit epochs, thresholds and prices, so this module never reads
//! the clock, the environment or the filesystem.
#![forbid(unsafe_code)]

pub mod abierta;
pub mod carga;
pub mod enriquece;
pub mod foto;
pub mod relojes;
pub mod roles;
pub mod sellos;
pub mod tokens;

use serde_json::Value;

/// Open-request urgency, least to most urgent (shared with the view).
pub const ETAPAS_EN_CURSO: &[&str] = &[
    "devuelta",
    "gate cola",
    "gate corre",
    "revisión",
    "dev",
    "por lanzar",
    "buzón",
    "línea",
];
/// Return causes; infrastructure reds cost the gate, never the dev.
pub const CAUSA_DEV: &str = "rojo-dev";
pub const CAUSA_INFRA: &str = "rojo-infra";
pub const CAUSAS: &[&str] = &["rojo-dev", "sin-rojo", "rojo-infra", "reemplazada"];
pub const TRAMOS_CICLO: &[&str] = &[
    "lanzar_entrega",
    "entrega_aprobada",
    "aprobada_main",
    "total",
];
const MOTIVOS_INFRA: &[&str] = &["sin-conteo", "conteo-ambiguo", "tope", "error"];

pub(crate) fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// Median preserving the element type on odd counts (matches statistics.median).
pub(crate) fn mediana_val(vals: &[&Value]) -> Value {
    let mut xs: Vec<f64> = vals.iter().filter_map(|v| num(v)).collect();
    if xs.is_empty() {
        return Value::Null;
    }
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = xs.len();
    if n % 2 == 1 {
        vals_ordenados(vals)[n / 2].clone()
    } else {
        Value::from((xs[n / 2 - 1] + xs[n / 2]) / 2.0)
    }
}

fn vals_ordenados(vals: &[&Value]) -> Vec<Value> {
    let mut vs: Vec<Value> = vals.iter().map(|v| (*v).clone()).collect();
    vs.sort_by(|a, b| {
        num(a)
            .partial_cmp(&num(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    vs
}

/// Nearest-rank p90 (matches firmas._p90); None on empty instead of crashing.
pub(crate) fn p90_val(vals: &[&Value]) -> Value {
    if vals.is_empty() {
        return Value::Null;
    }
    let vs = vals_ordenados(vals);
    let k = ((0.9 * vs.len() as f64).ceil() as usize).saturating_sub(1);
    vs[k.min(vs.len() - 1)].clone()
}

pub(crate) fn mediana_f64(mut xs: Vec<f64>) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = xs.len();
    Some(if n % 2 == 1 {
        xs[n / 2]
    } else {
        (xs[n / 2 - 1] + xs[n / 2]) / 2.0
    })
}

fn p90_f64(mut xs: Vec<f64>) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let k = ((0.9 * xs.len() as f64).ceil() as usize).saturating_sub(1);
    Some(xs[k.min(xs.len() - 1)])
}

pub(crate) fn redondea1(x: f64) -> f64 {
    (x * 10.0).round_ties_even() / 10.0
}

pub(crate) fn redondea3(x: f64) -> f64 {
    (x * 1000.0).round_ties_even() / 1000.0
}

pub(crate) fn redondea0(x: f64) -> i64 {
    x.round_ties_even() as i64
}

/// Whole-number float from an int-only median (matches int(mediana)).
pub(crate) fn entero_o_decimal(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 9e15 {
        Value::from(x as i64)
    } else {
        Value::from(x)
    }
}

/// A real gate failure: never `cache`, `ok-incremental`, `rojo-sin-fix` or missing.
pub fn es_rojo_real(fila: &Value) -> bool {
    let etapa = fila.get("etapa").and_then(Value::as_str).unwrap_or("");
    if etapa == "rojo-sin-fix" {
        return false;
    }
    match fila.get("resultado") {
        None => false,
        Some(Value::String(r)) => !matches!(r.as_str(), "ok" | "cache" | "ok-incremental"),
        Some(_) => true,
    }
}

/// Gate runs only: no stage or the merged stage.
pub fn es_corrida_gate(fila: &Value) -> bool {
    match fila.get("etapa") {
        None => true,
        Some(Value::Null) => true,
        Some(Value::String(e)) => e == "fusionado",
        Some(_) => false,
    }
}

/// Single `rojo-sin-fix` row state: detecta, no-detecta or tope.
pub fn rojo_sin_fix_estado(fila: &Value) -> Option<&'static str> {
    let etapa = fila.get("etapa").and_then(Value::as_str)?;
    if etapa != "rojo-sin-fix" {
        return None;
    }
    if fila
        .get("cache")
        .is_some_and(|c| !c.is_null() && c != &Value::Bool(false))
    {
        return None;
    }
    match fila.get("resultado").and_then(Value::as_str) {
        Some("rojo") => Some("detecta"),
        Some("ok") => Some("no-detecta"),
        _ => Some("tope"),
    }
}

/// Only delivery recognition: today and the historic stage.
pub fn es_entrega(fila: &Value) -> bool {
    matches!(
        fila.get("etapa").and_then(Value::as_str),
        Some("entrega") | Some("incremental")
    )
}

pub(crate) fn tests_fallidos(fila: &Value) -> Vec<String> {
    let mut nombres: Vec<String> = fila
        .get("fallos")
        .and_then(Value::as_array)
        .map(|fs| {
            fs.iter()
                .filter_map(Value::as_str)
                .map(|f| {
                    let f = f
                        .strip_prefix("FAIL: ")
                        .or_else(|| f.strip_prefix("ERROR: "))
                        .unwrap_or(f);
                    f.trim().to_string()
                })
                .filter(|f| !f.is_empty())
                .collect()
        })
        .unwrap_or_default();
    nombres.sort();
    nombres.dedup();
    nombres
}

fn motivo_infra(fila: &Value) -> bool {
    match fila.get("motivo").and_then(Value::as_str) {
        Some(m) => MOTIVOS_INFRA.iter().any(|x| m.contains(x)),
        None => false,
    }
}

fn es_infra(fila: &Value, t: f64, ventana_s: f64, rojos: &[(f64, String, Vec<String>)]) -> bool {
    let tests = tests_fallidos(fila);
    if tests.is_empty() || motivo_infra(fila) {
        return true;
    }
    let ticket = fila
        .get("ticket")
        .or_else(|| fila.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("");
    rojos.iter().any(|(momento, otro, otros)| {
        otro != ticket
            && (t - momento).abs() <= ventana_s
            && tests.iter().any(|x| otros.contains(x))
    })
}

/// Return cause of one gate row, over the already known reds and superseded set.
pub fn causa_devolucion(
    fila: &Value,
    superseded: &[String],
    rojos: &[(f64, String, Vec<String>)],
    t: f64,
    ventana_s: f64,
) -> Option<&'static str> {
    if fila
        .get("superseded")
        .is_some_and(|v| !v.is_null() && v != &Value::Bool(false))
    {
        return Some("reemplazada");
    }
    if let Some(id) = fila.get("id").and_then(Value::as_str) {
        if superseded.iter().any(|s| s == id) {
            return Some("reemplazada");
        }
    }
    if es_entrega(fila) && es_rojo_real(fila) {
        return Some(if es_infra(fila, t, ventana_s, rojos) {
            CAUSA_INFRA
        } else {
            CAUSA_DEV
        });
    }
    if fila.get("etapa").and_then(Value::as_str) == Some("rojo-sin-fix")
        && rojo_sin_fix_estado(fila) == Some("no-detecta")
    {
        return Some("sin-rojo");
    }
    None
}

/// Full, incremental or cached run.
pub fn clase_gate(fila: &Value) -> &'static str {
    if fila.get("resultado").and_then(Value::as_str) == Some("cache")
        || fila.get("modo").and_then(Value::as_str) == Some("cache")
    {
        return "cache";
    }
    if fila.get("resultado").and_then(Value::as_str) == Some("ok-incremental")
        || fila.get("modo").and_then(Value::as_str) == Some("incremental")
    {
        return "incremental";
    }
    "completa"
}

pub fn tarifa(precios: &Value, modelo: Option<&str>) -> Option<[f64; 3]> {
    let nombre = modelo?;
    // The panel keeps showing the full store id, but the tariff keys are
    // bare ids: a provider-prefixed id (`opencode-go/muse-spark-1.3`)
    // values at its bare id. The full id wins when both exist.
    if let Some(t) = tarifa_de(precios, nombre) {
        return Some(t);
    }
    let sin_prefijo = nombre.split_once('/').map(|(_, resto)| resto)?;
    tarifa_de(precios, sin_prefijo)
}

fn tarifa_de(precios: &Value, nombre: &str) -> Option<[f64; 3]> {
    let t = precios.get(nombre)?;
    let mut vals = [0.0; 3];
    for (i, c) in ["entrada", "cache", "salida"].iter().enumerate() {
        vals[i] = num(t.get(*c)?)?;
    }
    Some(vals)
}

/// Whether a drained model name stays in the token count: everything but
/// the `<synthetic>` sampler mark. Rows without an attributable model still
/// count (as model None, without USD, never named under `sin tarifa`); only
/// synthetic messages never happened. Filtering lives in the reader
/// (`seccion_tokens`), never at display time in the panel.
pub fn countable_model(modelo: Option<&str>) -> bool {
    modelo != Some("<synthetic>")
}

pub(crate) fn dia_de(t: f64, tz_off: f64) -> i64 {
    ((t + tz_off) / 86400.0).floor() as i64
}
