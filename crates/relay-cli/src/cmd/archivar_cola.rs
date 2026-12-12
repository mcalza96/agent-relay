//! `archivar_cola` (RUST-70-STATUS): the log/durations archive legs.
//!
//! FUENTE-UNICA-R4 cut the receipt pass (`_poda_recibos`): with the write
//! cut the projector lands no receipt files in the queue, so there is
//! nothing to prune into `.lanzar/archivo/` any more. What remains: old
//! terminal lines of the launch log move to monthly files behind a
//! verified backup (`lanzar_log`); the durations JSONL is trimmed to the
//! window per test (`duraciones`, discarded).

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use relay_board::archivar as a;

use super::archivar_piernas::{anexar, id_de};

/// Ids with a terminal certificate come from `relay_log::terminal_ids_at`
/// (FUENTE-UNICA-S2 item 4c: the queue walk lives in `relay-log`).
/// Old terminal lines of the launch log to monthly files (`lanzar_log`).
pub fn lanzar_log(gestion: &Path, ahora: f64, seco: bool) -> Vec<String> {
    let qdir = gestion.join("inbox").join(".lanzar");
    let log = qdir.join("log");
    let Ok(crudo) = std::fs::read_to_string(&log) else {
        return Vec::new();
    };
    let lineas: Vec<&str> = crudo.lines().collect();
    if lineas.is_empty() {
        return Vec::new();
    }
    let finales = relay_log::terminal_ids_at(&gestion.join("inbox"));
    let limite = ahora - a::LANZAR_LOG_HORAS * 3600.0;
    let mut quedan = Vec::new();
    let mut por_mes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for linea in &lineas {
        let datos: Option<serde_json::Value> = serde_json::from_str(linea).ok();
        let (pid, t) = match &datos {
            Some(serde_json::Value::Object(m)) => (
                m.get("id").and_then(|v| v.as_str()).map(str::to_string),
                m.get("ts")
                    .or_else(|| m.get("created"))
                    .and_then(a::epoch_valor),
            ),
            _ => {
                quedan.push((*linea).to_string());
                continue;
            }
        };
        match (pid, t) {
            (Some(id), Some(e)) if e <= limite && finales.contains(&id) => {
                por_mes
                    .entry(a::mes_de(e))
                    .or_default()
                    .push((*linea).to_string());
            }
            _ => quedan.push((*linea).to_string()),
        }
    }
    if por_mes.is_empty() {
        return Vec::new();
    }
    let total: usize = por_mes.values().map(Vec::len).sum();
    if seco {
        return vec![format!(
            ".lanzar/log: {total} líneas terminales (dry-run: no se movió nada)"
        )];
    }
    // Verified backup first: reread byte for byte, move nothing on mismatch.
    let respaldo = qdir
        .join("archivo")
        .join(format!("log-respaldo-{}", a::sello_respaldo(ahora)));
    let _ = std::fs::create_dir_all(respaldo.parent().unwrap_or_else(|| Path::new(".")));
    if std::fs::write(&respaldo, &crudo).is_err() {
        return Vec::new();
    }
    if std::fs::read_to_string(&respaldo).unwrap_or_default() != crudo {
        eprintln!(
            "warn: {}: el respaldo no calza; no se mueve nada",
            respaldo.display()
        );
        return Vec::new();
    }
    for (mes, filas) in &por_mes {
        anexar(&qdir.join("archivo").join(format!("log-{mes}")), filas);
    }
    let actuales: Vec<String> = std::fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    let movidos: HashSet<String> = por_mes
        .values()
        .flatten()
        .filter_map(|l| id_de(l))
        .collect();
    let finales_vivo: Vec<String> = actuales
        .into_iter()
        .filter(|l| id_de(l).is_none_or(|id| !movidos.contains(&id)))
        .collect();
    let mut salida = finales_vivo.join("\n");
    if !finales_vivo.is_empty() {
        salida.push('\n');
    }
    let _ = std::fs::write(&log, salida);
    vec![format!(
        ".lanzar/log: {total} líneas a .lanzar/archivo/log-AAAA-MM"
    )]
}

/// Trim the durations JSONL to the window per test (`duraciones`).
pub fn duraciones(gestion: &Path, seco: bool) -> Vec<String> {
    let ruta = gestion.join(".sesiones").join("duraciones-tests.jsonl");
    let Ok(crudo) = std::fs::read_to_string(&ruta) else {
        return Vec::new();
    };
    let lineas: Vec<String> = crudo.lines().map(str::to_string).collect();
    let conservar = a::indices_ventana(&lineas, a::VENTANA_TEST);
    let quedan: Vec<&String> = lineas
        .iter()
        .enumerate()
        .filter(|(i, _)| conservar.contains(i))
        .map(|(_, l)| l)
        .collect();
    let recortadas = lineas.len() - quedan.len();
    if recortadas == 0 {
        return Vec::new();
    }
    if !seco {
        let mut salida = quedan
            .iter()
            .map(|l| l.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if !quedan.is_empty() {
            salida.push('\n');
        }
        let _ = std::fs::write(&ruta, salida);
    }
    vec![format!(
        "duraciones-tests.jsonl: {recortadas} líneas recortadas ({} → {}, ventana {})",
        lineas.len(),
        quedan.len(),
        a::VENTANA_TEST
    )]
}
