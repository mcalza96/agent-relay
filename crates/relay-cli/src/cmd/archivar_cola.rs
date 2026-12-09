//! `archivar_cola` (RUST-70-STATUS): the queue/log/durations archive legs.
//!
//! Terminal receipts of archived tickets leave the queue with their log
//! lines (`_poda_recibos`); old terminal lines of the launch log move to
//! monthly files behind a verified backup (`lanzar_log`); the durations
//! JSONL is trimmed to the window per test (`duraciones`, discarded).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use relay_board::archivar as a;

use super::archivar_piernas::{anexar, id_de};

pub fn poda_recibos(gestion: &Path, ahora: f64, seco: bool) -> Vec<String> {
    let qdir = gestion.join("inbox").join(".lanzar");
    if !qdir.is_dir() {
        return Vec::new();
    }
    let objetivo = a::objetivo_recibos(gestion);
    let log = qdir.join("log");
    let lineas_log: Vec<String> = std::fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    let mut por_id: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    for linea in &lineas_log {
        if let (Some(pid), Ok(v)) = (
            id_de(linea),
            serde_json::from_str::<serde_json::Value>(linea),
        ) {
            por_id.insert(pid, v);
        }
    }
    // (origen, destino, mes, id) for every record leaving the queue.
    let mut salidas: Vec<(PathBuf, PathBuf, String, String)> = Vec::new();
    let mut entregas: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&qdir) {
        let mut ps: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        ps.sort();
        entregas = ps;
    }
    for ruta in &entregas {
        let nombre = ruta
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (es_entrega, es_bloqueo) =
            (nombre.ends_with(".delivery"), nombre.ends_with(".blocked"));
        if !es_entrega && !es_bloqueo {
            continue;
        }
        let datos: serde_json::Value = std::fs::read_to_string(ruta)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(serde_json::Value::Null);
        let mapa = datos.as_object();
        let pid = mapa
            .and_then(|m| m.get("id").and_then(|v| v.as_str()))
            .map(str::to_string)
            .unwrap_or_else(|| {
                nombre
                    .trim_end_matches(".delivery")
                    .trim_end_matches(".blocked")
                    .split("--")
                    .next()
                    .unwrap_or("")
                    .to_string()
            });
        let ticket = mapa
            .and_then(|m| m.get("ticket").and_then(|v| v.as_str()))
            .map(str::to_string)
            .unwrap_or_else(|| pid.split("--").next().unwrap_or("").to_string());
        if es_entrega {
            let estado = mapa
                .and_then(|m| m.get("status").and_then(|v| v.as_str()))
                .unwrap_or("");
            if !a::FINALES.contains(&relay_log::consultas::normalizar(estado))
                || !objetivo.contains(&ticket)
            {
                continue;
            }
            let sello = por_id
                .get(&pid)
                .and_then(|v| v.get("ts"))
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let mes = a::mes_de(a::epoch_valor(&sello).unwrap_or(ahora));
            salidas.push((
                ruta.clone(),
                qdir.join("archivo").join(&mes).join(&nombre),
                mes,
                pid,
            ));
        } else {
            let sello = mapa
                .and_then(|m| m.get("ts").or_else(|| m.get("created")))
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let ep = a::epoch_valor(&sello);
            let viejo = ep.is_some_and(|e| ahora - e > a::BLOCKED_DIAS * 86400.0);
            if !objetivo.contains(&ticket) && !viejo {
                continue;
            }
            let mes = a::mes_de(ep.unwrap_or(ahora));
            salidas.push((
                ruta.clone(),
                qdir.join("archivo").join(&mes).join(&nombre),
                mes,
                pid,
            ));
        }
    }
    let mut movidos: BTreeMap<String, String> = BTreeMap::new();
    for (src, dst, mes, pid) in &salidas {
        if dst.exists() {
            continue;
        }
        if !seco {
            let _ = std::fs::create_dir_all(dst.parent().unwrap_or_else(|| Path::new(".")));
            if std::fs::rename(src, dst).is_err() {
                continue;
            }
        }
        movidos.insert(pid.clone(), mes.clone());
    }
    if movidos.is_empty() {
        return Vec::new();
    }
    let mut hechos = vec![format!(
        ".lanzar: {} registros a .lanzar/archivo/AAAA-MM/",
        movidos.len()
    )];
    let archivadas: Vec<&String> = lineas_log
        .iter()
        .filter(|l| id_de(l).is_some_and(|id| movidos.contains_key(&id)))
        .collect();
    for mes in movidos.values().collect::<BTreeSet<_>>() {
        let filas: Vec<String> = archivadas
            .iter()
            .filter(|l| id_de(l).is_some_and(|id| movidos.get(&id) == Some(mes)))
            .map(|l| (*l).clone())
            .collect();
        if !seco {
            anexar(&qdir.join("archivo").join(mes).join("log"), &filas);
        }
    }
    if !seco && !archivadas.is_empty() {
        let finales: Vec<&String> = lineas_log
            .iter()
            .filter(|l| id_de(l).is_none_or(|id| !movidos.contains_key(&id)))
            .collect();
        let mut salida = finales
            .iter()
            .map(|l| l.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if !finales.is_empty() {
            salida.push('\n');
        }
        let _ = std::fs::write(&log, salida);
    }
    hechos.push(format!(
        ".lanzar/log: {} líneas a .lanzar/archivo/AAAA-MM/log",
        archivadas.len()
    ));
    hechos
}

/// Ids with a terminal certificate: a FINAL `.delivery` (live or archived)
/// or a `<id>.json.discarded` (live or archived).
fn finales_lanzar(qdir: &Path) -> HashSet<String> {
    let mut finales = HashSet::new();
    for base in [qdir.to_path_buf(), qdir.join("archivo")] {
        let Ok(rd) = std::fs::read_dir(&base) else {
            continue;
        };
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            if p.is_dir() {
                if let Ok(rd2) = std::fs::read_dir(&p) {
                    for f in rd2.filter_map(|f| f.ok()) {
                        nota_final(f.path(), &mut finales);
                    }
                }
                continue;
            }
            nota_final(p, &mut finales);
        }
    }
    finales
}

fn nota_final(p: PathBuf, finales: &mut HashSet<String>) {
    let nombre = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some(pid) = nombre.strip_suffix(".json.discarded") {
        finales.insert(pid.to_string());
    } else if nombre.ends_with(".delivery") {
        let datos: Option<serde_json::Value> = std::fs::read_to_string(&p)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
        if let Some(m) = datos.and_then(|v| v.as_object().cloned()) {
            let estado = m.get("status").and_then(|v| v.as_str()).unwrap_or("");
            let pid = m
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| nombre.trim_end_matches(".delivery").to_string());
            if a::FINALES.contains(&relay_log::consultas::normalizar(estado)) {
                finales.insert(pid);
            }
        }
    }
}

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
    let finales = finales_lanzar(&qdir);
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
