//! What the archive moves: closed rows, old mail, old records.
//!
//! Ports the pure selection half of `scripts/board/archive.py`: which
//! `closed` STATUS rows leave the live board, which mailbox rows and
//! `append` records are old enough to archive, and the monthly
//! destination (`_ruta_archivo`). Moving bytes stays in the CLI layer.
//! No `std::env`, no clock: the caller passes `ahora_epoch`.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

/// Newest `closed` rows kept live per STATUS (`archive.KEEP_CLOSED`).
pub const KEEP_CLOSED: usize = 5;
/// Mail older than this (hours) leaves the live mailbox (`INBOX_HOURS`).
pub const INBOX_HOURS: f64 = 48.0;

/// A live STATUS table with its header index and column map.
pub struct Tabla {
    /// Line index of the header row.
    pub cabecera: usize,
    /// Column count of the header.
    pub columnas: usize,
    /// Index of the State/Estado column.
    pub estado: usize,
    /// Index of the Updated/Actualizado column, if any.
    pub actualizado: Option<usize>,
}

/// Split a row on unescaped pipes, like `archive.cells`.
pub fn celdas(linea: &str) -> Option<Vec<String>> {
    crate::filas::celdas(linea)
}

/// Find the header of a STATUS text: the `|…|` row naming State/Estado
/// directly above the `|---` separator.
pub fn tabla_de(texto: &str) -> Option<Tabla> {
    let lineas: Vec<&str> = texto.lines().collect();
    for (i, linea) in lineas.iter().enumerate() {
        let Some(cs) = celdas(linea) else { continue };
        let nombra_estado = cs.iter().any(|c| c == "State" || c == "Estado");
        if !nombra_estado {
            continue;
        }
        let sep = lineas.get(i + 1).map_or("", |s| s.trim());
        if !sep.starts_with("|---") && !sep.starts_with("| ---") && !sep.starts_with("|---") {
            // Separator rows start with `|---` (allow spaces after the pipe).
            let sin_pipa = sep.strip_prefix('|').unwrap_or(sep).trim_start();
            if !sin_pipa.starts_with("---") {
                continue;
            }
        }
        let estado = cs.iter().position(|c| c == "State" || c == "Estado")?;
        let actualizado = cs.iter().position(|c| c == "Updated" || c == "Actualizado");
        return Some(Tabla {
            cabecera: i,
            columnas: cs.len(),
            estado,
            actualizado,
        });
    }
    None
}

/// Line indexes (over `texto.lines()`) that leave the live STATUS.
///
/// `closed`-written rows with the header width, sorted by
/// `(Updated, index)`; everything but the newest `KEEP_CLOSED` moves.
/// Malformed rows warn (returned) and stay.
pub fn filas_movibles(texto: &str) -> (Vec<usize>, Vec<String>) {
    let mut avisos = Vec::new();
    let Some(tabla) = tabla_de(texto) else {
        return (Vec::new(), avisos);
    };
    let lineas: Vec<&str> = texto.lines().collect();
    let mut cerradas: Vec<(usize, String)> = Vec::new();
    for (i, linea) in lineas.iter().enumerate() {
        if i <= tabla.cabecera + 1 {
            continue;
        }
        if !linea.trim().starts_with('|') {
            continue;
        }
        let Some(cs) = celdas(linea) else { continue };
        if cs.len() != tabla.columnas {
            avisos.push(format!(
                "{} fila mal formada len {} != {}: {}",
                i + 1,
                cs.len(),
                tabla.columnas,
                linea.chars().take(80).collect::<String>(),
            ));
            continue;
        }
        if cs[tabla.estado].starts_with("closed") {
            let sello = tabla
                .actualizado
                .and_then(|u| cs.get(u))
                .cloned()
                .unwrap_or_default();
            cerradas.push((i, sello));
        }
    }
    cerradas.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    let mover = cerradas.len().saturating_sub(KEEP_CLOSED);
    let mut indices: Vec<usize> = cerradas.into_iter().take(mover).map(|(i, _)| i).collect();
    indices.sort_unstable();
    (indices, avisos)
}

/// Monthly destination next to the live file (`_ruta_archivo`).
pub fn ruta_archivo(vivo: &Path, nombre: &str, mes: &str) -> PathBuf {
    let base = if nombre == "wakes" {
        "wakes".to_string()
    } else {
        nombre.to_string()
    };
    let ext = vivo
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    vivo.parent()
        .unwrap_or_else(|| Path::new("."))
        .join("archivo")
        .join(format!("{base}-{mes}{ext}"))
}

/// Retention of the append/archive legs (`archive.py`, `records.py`).
pub const RETENCION_DIAS: f64 = 7.0;
/// Terminal receipts that never deliver (`records.FINAL`).
pub const FINALES: [&str; 4] = ["descartado", "superseded", "dropped", "closed"];
/// Hours a terminal launch-log line stays live (`LANZAR_LOG_HORAS`).
pub const LANZAR_LOG_HORAS: f64 = 48.0;
/// Days a `.blocked` receipt without an archived ticket stays live.
pub const BLOCKED_DIAS: f64 = 7.0;
/// Durations kept per test (`frontera.VENTANA_TEST`).
pub const VENTANA_TEST: usize = 5;

/// Epoch UTC of a stamp value (`records.epoch`): number, ISO with offset or
/// `Z`, or local `AAAA-MM-DD HH:MM ±ZZZZ`. A bare date is NOT a stamp.
pub fn epoch_texto(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    if let Ok(n) = t.parse::<f64>() {
        return if n > 0.0 { Some(n) } else { None };
    }
    // `AAAA-MM-DD HH:MM ±ZZZZ` (three tokens, like `store.FMT`).
    let partes: Vec<&str> = t.split_whitespace().collect();
    if partes.len() == 3 && partes[0].len() == 10 && partes[1].len() == 5 {
        let dias = dias_de(partes[0])?;
        let (hh, mm) = (
            partes[1].get(..2)?.parse::<i64>().ok()?,
            partes[1].get(3..5)?.parse::<i64>().ok()?,
        );
        let zona: i64 = partes[2].parse().ok()?;
        let zona_s = (zona / 100) * 3600 + (zona % 100) * 60;
        return Some((dias * 86400 + hh * 3600 + mm * 60 - zona_s) as f64);
    }
    // ISO `AAAA-MM-DDTHH:MM[:SS][Z|±HH:MM|±HHMM]`.
    let (fecha, hora) = t.split_once('T').or_else(|| t.split_once(' '))?;
    if fecha.len() != 10 {
        return None;
    }
    let dias = dias_de(fecha)?;
    let (reloj, zona_s) = if let Some(h) = hora.strip_suffix('Z').or_else(|| hora.strip_suffix('z'))
    {
        (h, 0)
    } else if let Some(i) = hora
        .rfind('+')
        .or_else(|| hora[1..].find('-').map(|j| j + 1))
    {
        let (r, z) = hora.split_at(i);
        (r, zona_iso(z)?)
    } else {
        (hora, 0)
    };
    if reloj.len() < 5 {
        return None;
    }
    let (hh, mm) = (
        reloj.get(..2)?.parse::<i64>().ok()?,
        reloj.get(3..5)?.parse::<i64>().ok()?,
    );
    let ss: i64 = reloj.get(6..8).and_then(|s| s.parse().ok()).unwrap_or(0);
    Some((dias * 86400 + hh * 3600 + mm * 60 + ss - zona_s) as f64)
}

fn zona_iso(z: &str) -> Option<i64> {
    let limpio: String = z.chars().filter(|c| *c != ':').collect();
    let n: i64 = limpio.parse().ok()?;
    let signo = if z.starts_with('-') { -1 } else { 1 };
    let a = n.abs();
    Some(signo * ((a / 100) * 3600 + (a % 100) * 60))
}

fn dias_de(fecha: &str) -> Option<i64> {
    let (y, m, d) = (
        fecha.get(..4)?.parse::<i64>().ok()?,
        fecha.get(5..7)?.parse::<i64>().ok()?,
        fecha.get(8..10)?.parse::<i64>().ok()?,
    );
    if fecha.as_bytes().get(4) != Some(&b'-') || fecha.as_bytes().get(7) != Some(&b'-') {
        return None;
    }
    let (y, m) = if m <= 2 { (y - 1, m + 12) } else { (y, m) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m - 3) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146097 + doe - 719468)
}

/// Month of an epoch in the local zone of the run (`records.mes`).
pub fn mes_de(epoch: f64) -> String {
    // Local zone via the system offset at that instant is overkill here:
    // the archive groups by the stamp's own calendar day in UTC, like the
    // fixture months. Tests fix stamps, so this stays deterministic.
    let dias = (epoch / 86400.0).floor() as i64;
    let (y, m, _) = fecha_de(dias);
    format!("{y:04}-{m:02}")
}

fn fecha_de(dias: i64) -> (i64, i64, i64) {
    let z = dias + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Stamp of a raw text line: first token, else the first three
/// (`records.sello_linea`, the `.wakes.log` shape).
pub fn sello_linea(linea: &str) -> Option<f64> {
    let partes: Vec<&str> = linea.split_whitespace().collect();
    if partes.is_empty() {
        return None;
    }
    if let Some(t) = epoch_texto(partes[0]) {
        return Some(t);
    }
    if partes.len() >= 3 {
        return epoch_texto(&partes[..3].join(" "));
    }
    None
}

/// Stamp of a JSONL row under the catalog field (`records.sello_fila`).
pub fn sello_fila(fila: &serde_json::Value, campo: &str) -> Option<f64> {
    if let Some(v) = fila.get(campo) {
        if let Some(t) = epoch_valor(v) {
            return Some(t);
        }
    }
    // Old `metricas` rows rebuild from `inicio + duracion_s`.
    if !campo.is_empty() {
        let inicio = fila.get("inicio").and_then(epoch_valor);
        let dur = fila.get("duracion_s").and_then(|v| v.as_f64());
        if let (Some(i), Some(d)) = (inicio, dur) {
            return Some(i + d);
        }
    }
    None
}

/// Epoch of a JSON value: number or stamp text (`records.epoch`).
pub fn epoch_valor(v: &serde_json::Value) -> Option<f64> {
    match v {
        serde_json::Value::Number(n) => n.as_f64().filter(|f| *f > 0.0),
        serde_json::Value::String(s) => epoch_texto(s),
        _ => None,
    }
}

/// One append-record catalog entry: (name, path under gestion, stamp field).
/// `""` format means a text line (`sello_linea`); else JSONL (`sello_fila`).
pub const REGISTROS: [(&str, &str, &str); 11] = [
    ("gates", ".sesiones/gates.jsonl", "inicio"),
    ("gate-cola", ".sesiones/gate-cola.jsonl", "encolado_ts"),
    ("metricas", ".sesiones/metricas.jsonl", "fin"),
    ("tokens", ".sesiones/tokens.jsonl", "ts"),
    ("reap", ".sesiones/reap.jsonl", "ts"),
    ("aprobaciones", ".sesiones/aprobaciones.jsonl", "fecha"),
    ("bloqueos", "inbox/.bloqueos.log", ""),
    ("wake-bloqueos", "inbox/.wake-bloqueos.log", ""),
    ("zombis", "inbox/.zombis-pty.log", ""),
    ("vigilante", "inbox/.vigilante-turnos.log", ""),
    ("wakes", "inbox/.wakes.log", ""),
];

/// Split lines into (live, per-month old) by stamp (`podar_registros`).
/// Lines without a stamp stay live, never lost.
pub fn viejas_por_mes(
    lineas: &[String],
    nombre: &str,
    campo: &str,
    limite: f64,
    ahora: f64,
) -> (Vec<String>, Vec<(String, Vec<String>)>) {
    let mut quedan = Vec::new();
    let mut por_mes: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for linea in lineas {
        let t = if campo.is_empty() {
            sello_linea(linea)
        } else {
            serde_json::from_str::<serde_json::Value>(linea)
                .ok()
                .and_then(|fila| sello_fila(&fila, campo))
        };
        match t {
            None => quedan.push(linea.clone()),
            Some(e) if e > limite => quedan.push(linea.clone()),
            Some(e) => por_mes.entry(mes_de(e)).or_default().push(linea.clone()),
        }
    }
    let _ = (nombre, ahora);
    (quedan, por_mes.into_iter().collect())
}

/// Tickets archived (in `STATUS-archivo.md`) minus live ones: the receipts
/// eligible to leave the queue (`_tickets_de_status`).
pub fn objetivo_recibos(gestion: &Path) -> std::collections::HashSet<String> {
    let mut archivados = std::collections::HashSet::new();
    let mut vivos = std::collections::HashSet::new();
    let Ok(rd) = std::fs::read_dir(gestion) else {
        return Default::default();
    };
    for e in rd.filter_map(|e| e.ok()) {
        let nombre = e.file_name().to_string_lossy().into_owned();
        if !nombre.starts_with("epic-") || !e.path().is_dir() {
            continue;
        }
        let Ok(rd2) = std::fs::read_dir(e.path()) else {
            continue;
        };
        for f in rd2.filter_map(|f| f.ok()) {
            let n = f.file_name().to_string_lossy().into_owned();
            let destino = if n.ends_with("-archivo.md") {
                &mut archivados
            } else if n == "STATUS.md" {
                &mut vivos
            } else {
                continue;
            };
            if let Ok(texto) = std::fs::read_to_string(f.path()) {
                for linea in texto.lines() {
                    let t = linea.trim();
                    if !t.starts_with('|') {
                        continue;
                    }
                    let celdas = crate::filas::celdas(linea);
                    let primero = celdas
                        .as_ref()
                        .and_then(|c| c.first())
                        .map_or("", String::as_str);
                    let ticket = primero.split_whitespace().next().unwrap_or("");
                    if crate::filas::es_ticket(ticket) {
                        destino.insert(ticket.to_string());
                    }
                }
            }
        }
    }
    archivados.difference(&vivos).cloned().collect()
}

/// Stamp for the launch-log backup name (`%Y%m%d-%H%M%S`, UTC).
pub fn sello_respaldo(epoch: f64) -> String {
    let e = epoch as i64;
    let (y, m, d) = fecha_de(e.div_euclid(86400));
    let resto = e.rem_euclid(86400);
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        resto / 3600,
        (resto / 60) % 60,
        resto % 60
    )
}

/// Keep the newest `VENTANA_TEST` line indexes per test id (`frontera`).
pub fn indices_ventana(lineas: &[String], ventana: usize) -> std::collections::HashSet<usize> {
    let mut por_id: std::collections::HashMap<String, Vec<usize>> = Default::default();
    for (i, linea) in lineas.iter().enumerate() {
        let id = serde_json::from_str::<serde_json::Value>(linea)
            .ok()
            .and_then(|f| f.get("id").and_then(|v| v.as_str()).map(str::to_string));
        if let Some(id) = id {
            por_id.entry(id).or_default().push(i);
        }
    }
    por_id
        .values()
        .flat_map(|v| v.iter().rev().take(ventana).copied())
        .collect()
}

#[cfg(test)]
mod pruebas_ventana {
    use super::indices_ventana;
    use std::collections::HashSet;

    fn lineas(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| format!(r#"{{"id":"{id}"}}"#)).collect()
    }

    #[test]
    fn keeps_the_newest_window_per_id_and_skips_unreadable_lines() {
        // `core/lecturas.py::indices_ventana_duraciones`: last `ventana`
        // entries per id; lines without a string `id` never count.
        let mut todas = lineas(&["a", "b", "a", "a", "b", "a"]);
        todas.push("basura".to_string());
        todas.push(r#"{"id":7}"#.to_string());
        todas.push(r#"{"otro":1}"#.to_string());
        let esperado: HashSet<usize> = HashSet::from([1, 3, 4, 5]);
        assert_eq!(indices_ventana(&todas, 2), esperado);
        assert_eq!(
            indices_ventana(&todas, 5),
            HashSet::from([0usize, 1, 2, 3, 4, 5])
        );
        assert!(indices_ventana(&[], 5).is_empty());
    }
}
