//! Quota marks and the pause, as the launcher reads them (RUST-91A-LANZADOR):
//! ports `wake_loop.reanudar_cuota`, `store.pause` and
//! `records.launch_records`. The resume rule is
//! [`crate::despertar_cuota::cuota_reencolados`].

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::{json, Value};

use super::reserva::escribir;
use super::tick::qdir;
use crate::despertar_cuota::cuota_reencolados;

/// Prefix of the `<inbox>/.cuota-<harness>` marks.
pub const CUOTA_PREFIJO: &str = ".cuota-";

/// Every launch record ([`relay_log::lanzamientos_todos`], FUENTE-UNICA-S6):
/// the table row overlaid on the frozen log line per id. A broken line is
/// skipped.
pub fn registros(root: &Path) -> Vec<Value> {
    relay_log::lanzamientos_todos(
        relay_log::connect_if_present(&relay_log::ruta_db(root)).as_ref(),
        root,
    )
}

/// The pause in force: `inbox/.pausa` = `<owner PM> <ticket> [why]`; the owner is `None` unless it starts with `PM`.
pub fn pausa(root: &Path) -> Option<Option<String>> {
    let texto = std::fs::read_to_string(root.join(".pausa")).ok()?;
    let primera = texto.lines().next().unwrap_or("");
    Some(
        primera
            .split_whitespace()
            .next()
            .filter(|w| w.starts_with("PM"))
            .map(str::to_string),
    )
}

/// Harness names with a quota mark in `root`.
pub fn marcas(root: &Path) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out: Vec<String> = dir
        .filter_map(Result::ok)
        .filter_map(|e| {
            e.file_name()
                .to_str()?
                .strip_prefix(CUOTA_PREFIJO)
                .map(str::to_string)
        })
        .collect();
    out.sort();
    out
}

/// Past its hour, clears the mark of `harness` and requeues only the sessions it names.
///
/// `stamp` is `%Y%m%d%H%M%S` of now (the new ids); returns the requeued
/// request ids. The caller logs `reanudado <harness>; reencolados <n>`.
pub fn reanudar(root: &Path, harness: &str, ahora: f64, stamp: &str, cuando: &str) -> Vec<String> {
    let ruta = root.join(format!("{CUOTA_PREFIJO}{harness}"));
    let Some(marca) = std::fs::read_to_string(&ruta)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    else {
        return Vec::new();
    };
    let Some(hasta) = marca
        .get("hasta")
        .and_then(Value::as_str)
        .and_then(relay_core::tiempo::parsear_iso)
    else {
        return Vec::new();
    };
    if hasta > ahora {
        return Vec::new();
    }
    let registros = registros(root);
    let reencolados = cuota_reencolados(&marca, &registros);
    if std::fs::remove_file(&ruta).is_err() {
        return Vec::new();
    }
    let mut vistos = BTreeSet::new();
    let mut salidos = Vec::new();
    for rid in reencolados {
        if !vistos.insert(rid.clone()) {
            continue;
        }
        let Some(entrada) = registros
            .iter()
            .find(|e| e.get("id").and_then(Value::as_str) == Some(&rid))
        else {
            continue;
        };
        let campo = |k: &str| entrada.get(k).and_then(Value::as_str).unwrap_or("");
        let pm = Some(campo("pm")).filter(|p| !p.is_empty()).unwrap_or("PO");
        let pid = format!("{}--{pm}--{stamp}-cuota-{rid}", campo("ticket"));
        let mut datos = entrada.clone();
        if let Some(m) = datos.as_object_mut() {
            m.retain(|k, _| !k.starts_with('_') && k != "session");
            m.insert("id".into(), json!(pid));
            m.insert("status".into(), json!("pending"));
            m.insert("retry".into(), json!(true));
            m.insert("cuota_reencolado".into(), json!(rid));
        }
        if escribir(
            root,
            &qdir(root).join(format!("{pid}.json")),
            &datos,
            cuando,
        )
        .is_ok()
        {
            salidos.push(rid);
        }
    }
    salidos
}
