//! Machine-load sample: one row per minute in `<gestion>/.sesiones/carga.jsonl`.
//!
//! The row format is the one the text panel always read (`ts`, `carga_*`,
//! `ncpu`, `mem_*`, `devs`, `suites`, `top`); the measurement is the shared
//! [`relay_core::carga`]. The file keeps at most [`RETENCION_S`] of history:
//! each new row prunes the older ones by their `ts`.
#![forbid(unsafe_code)]

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use relay_core::tiempo::{instante_de, parsear_iso};
use serde_json::{json, Value};

/// File name under `<gestion>/.sesiones`.
pub const ARCHIVO: &str = "carga.jsonl";
/// Seconds between two rows.
pub const INTERVALO_S: f64 = 60.0;
/// History kept: 24 h.
pub const RETENCION_S: f64 = 24.0 * 3600.0;
/// Processes kept in `top`.
const TOP: usize = 3;
/// Bytes read from the end of the file to find the last row.
const COLA_BYTES: u64 = 8192;

/// `ts` of the last parsable row, read from the tail of the file.
fn ultimo_ts(ruta: &Path) -> Option<f64> {
    let mut f = std::fs::File::open(ruta).ok()?;
    let largo = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(largo.saturating_sub(COLA_BYTES)))
        .ok()?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).ok()?;
    // A cut inside a multi-byte char only damages the first (partial) line.
    let texto = String::from_utf8_lossy(&bytes);
    texto.lines().rev().find_map(ts_de)
}

fn ts_de(linea: &str) -> Option<f64> {
    let v: Value = serde_json::from_str(linea).ok()?;
    parsear_iso(v.get("ts")?.as_str()?)
}

/// Dev slots held right now: open receipts `en_gate` with a live gate row,
/// or `lanzado` with a session running a turn. A store that cannot answer
/// counts the slot (fail closed), as the text panel did.
fn devs(gestion: &Path) -> u64 {
    use relay_harness::sesion::Opencode;
    let store = Opencode::ruta_del_entorno(&relay_core::entorno::Sistema).map(Opencode::en);
    let abiertas = crate::proyeccion::entregas_abiertas(&gestion.join("inbox"));
    abiertas
        .iter()
        .filter(|e| {
            let id = e.datos.get("id").and_then(Value::as_str);
            match e.datos.get("status").and_then(Value::as_str) {
                Some("en_gate") => crate::vida_lecturas::en_gate(gestion, id, None),
                Some("lanzado") => store
                    .as_ref()
                    .is_none_or(|o| o.pedido_ocupado(id.unwrap_or("")).unwrap_or(true)),
                _ => false,
            }
        })
        .count() as u64
}

/// Gate suites running now.
fn suites(gestion: &Path) -> u64 {
    relay_gate::cola_io::leer(gestion).map_or(0, |filas| {
        filas.iter().filter(|f| f.estado == "corriendo").count() as u64
    })
}

/// Appends the row of `ahora` unless the last one is under a minute old,
/// then drops rows older than 24 h. Best effort: a failure never stops the
/// tick. Returns whether a row was written.
pub fn muestrear(gestion: &Path, ahora: f64) -> bool {
    let Ok(dir) = relay_config::rutas::sesiones_de(gestion) else {
        return false;
    };
    let ruta = dir.join(ARCHIVO);
    if ultimo_ts(&ruta).is_some_and(|t| ahora - t < INTERVALO_S && ahora >= t) {
        return false;
    }
    let mut fila = relay_core::carga::medir();
    fila.insert("ts".into(), json!(instante_de(ahora)));
    fila.insert(
        "buzon".into(),
        json!(gestion.join("inbox").to_string_lossy()),
    );
    fila.insert("devs".into(), json!(devs(gestion)));
    fila.insert("suites".into(), json!(suites(gestion)));
    fila.insert("top".into(), relay_core::carga::top(TOP));
    let nueva = Value::Object(fila).to_string();

    let previo = std::fs::read_to_string(&ruta).unwrap_or_default();
    let limite = ahora - RETENCION_S;
    let vigente = |l: &&str| !l.trim().is_empty() && ts_de(l).is_none_or(|t| t >= limite);
    let podar = previo.lines().any(|l| !vigente(&l) && !l.trim().is_empty());
    if podar {
        let mut texto: String = previo
            .lines()
            .filter(vigente)
            .flat_map(|l| [l, "\n"])
            .collect();
        texto.push_str(&nueva);
        texto.push('\n');
        let tmp = ruta.with_extension("tmp");
        if std::fs::write(&tmp, texto).is_err() || std::fs::rename(&tmp, &ruta).is_err() {
            return false;
        }
        return true;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&ruta)
        .and_then(|mut f| writeln!(f, "{nueva}"))
        .is_ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn filas(gestion: &Path) -> Vec<Value> {
        std::fs::read_to_string(gestion.join(".sesiones").join(ARCHIVO))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    #[test]
    fn one_row_per_minute() {
        let dir = tempfile::tempdir().unwrap();
        let t0 = 1_800_000_000.0;
        assert!(muestrear(dir.path(), t0));
        assert!(!muestrear(dir.path(), t0 + 10.0), "same minute: no row");
        assert!(!muestrear(dir.path(), t0 + 59.0), "same minute: no row");
        assert!(muestrear(dir.path(), t0 + 60.0));
        let f = filas(dir.path());
        assert_eq!(f.len(), 2);
        assert_eq!(f[1]["ts"], json!(instante_de(t0 + 60.0)));
        assert_eq!(f[0]["suites"], json!(0));
        assert_eq!(f[0]["devs"], json!(0));
    }

    #[test]
    fn rows_older_than_a_day_are_pruned() {
        let dir = tempfile::tempdir().unwrap();
        let t0 = 1_800_000_000.0;
        assert!(muestrear(dir.path(), t0));
        assert!(muestrear(dir.path(), t0 + 3600.0));
        // 24 h and a bit after the first row: only it goes.
        assert!(muestrear(dir.path(), t0 + RETENCION_S + 60.0));
        let f = filas(dir.path());
        let ts: Vec<_> = f.iter().map(|r| r["ts"].clone()).collect();
        assert_eq!(
            ts,
            vec![
                json!(instante_de(t0 + 3600.0)),
                json!(instante_de(t0 + RETENCION_S + 60.0))
            ]
        );
    }
}
