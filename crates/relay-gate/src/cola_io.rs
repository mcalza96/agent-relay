//! Queue file I/O: the lock, the read and the atomic rewrite of
//! `.sesiones/gate-cola.jsonl`, and `enqueue` on top of `cola::encolar`.
//!
//! Ports `_bloqueo`, `_escribir`, `gate_leer` and the body of `encolar` from
//! `scripts/gate/queue.py`. The decision (dedup, replacement, seq) stays in
//! `cola`; here only the file, the lock and the displaced row.

use serde_json::Value;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::cola::{self, Entrada, Nuevo};
use crate::Error;

/// Queue file name under `.sesiones/`.
pub const COLA: &str = "gate-cola.jsonl";
/// Lock file name under `.sesiones/` (mutations only; reads never lock).
pub const BLOQUEO: &str = "gate-cola.lock";

fn io(path: &Path, e: impl std::fmt::Display) -> Error {
    Error::Io {
        path: path.display().to_string(),
        reason: e.to_string(),
    }
}

/// `<gestion>/.sesiones`, created when missing.
pub fn sesiones(gestion: &Path) -> Result<PathBuf, Error> {
    let dir = gestion.join(".sesiones");
    fs::create_dir_all(&dir).map_err(|e| io(&dir, e))?;
    Ok(dir)
}

/// Every row of the queue; a missing file is an empty queue, blank lines and
/// non-object lines are skipped (same as `gate_leer`).
pub fn leer(gestion: &Path) -> Result<Vec<Entrada>, Error> {
    let ruta = gestion.join(".sesiones").join(COLA);
    let texto = match fs::read_to_string(&ruta) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io(&ruta, e)),
    };
    let mut filas = Vec::new();
    for linea in texto.lines().filter(|l| !l.trim().is_empty()) {
        let valor: Value = serde_json::from_str(linea).map_err(|e| Error::Json {
            reason: format!("{}: {e}", ruta.display()),
        })?;
        if valor.is_object() {
            filas.push(serde_json::from_value(valor).map_err(|e| Error::Json {
                reason: format!("{}: {e}", ruta.display()),
            })?);
        }
    }
    Ok(filas)
}

/// Atomic rewrite (temp file, fsync, rename); the caller holds the lock.
pub fn escribir(gestion: &Path, filas: &[Entrada]) -> Result<(), Error> {
    let dir = sesiones(gestion)?;
    let ruta = dir.join(COLA);
    let tmp = dir.join(format!("{COLA}.tmp-{}", std::process::id()));
    let mut archivo = File::create(&tmp).map_err(|e| io(&tmp, e))?;
    for fila in filas {
        let linea = serde_json::to_string(fila).map_err(|e| Error::Json {
            reason: e.to_string(),
        })?;
        writeln!(archivo, "{linea}").map_err(|e| io(&tmp, e))?;
    }
    archivo.sync_all().map_err(|e| io(&tmp, e))?;
    fs::rename(&tmp, &ruta).map_err(|e| io(&ruta, e))
}

/// Runs `f` under the queue's exclusive file lock.
pub fn con_bloqueo<T>(gestion: &Path, f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    let ruta = sesiones(gestion)?.join(BLOQUEO);
    let candado = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&ruta)
        .map_err(|e| io(&ruta, e))?;
    candado.lock().map_err(|e| io(&ruta, e))?;
    let salida = f();
    let _ = candado.unlock();
    salida
}

/// What `enqueue` leaves: the live row and the pid owning the displaced one.
#[derive(Debug, Clone, PartialEq)]
pub struct Encolada {
    /// The live row for this request (new or the existing duplicate).
    pub fila: Entrada,
    /// Owner pid of the displaced running delivery, to kill.
    pub dueno_reemplazado: Option<i64>,
}

/// Enqueues under the lock and rewrites the file. A delivery row `cola`
/// displaced gets `fin = ahora_iso`; its owner pid is returned so
/// the caller kills it after the lock is released.
pub fn enqueue(gestion: &Path, nuevo: Nuevo, ahora_iso: &str) -> Result<Encolada, Error> {
    con_bloqueo(gestion, || {
        let mut filas = leer(gestion)?;
        let salida = cola::encolar(&mut filas, nuevo)?;
        let mut dueno_reemplazado = None;
        if let Some(reemplazo) = salida.reemplazo {
            dueno_reemplazado = reemplazo.resto.get("dueno").and_then(Value::as_i64);
            if let Some(fila) = filas.iter_mut().find(|p| p.id == reemplazo.id) {
                fila.resto.insert("fin".into(), Value::from(ahora_iso));
            }
        }
        escribir(gestion, &filas)?;
        Ok(Encolada {
            fila: filas[salida.indice].clone(),
            dueno_reemplazado,
        })
    })
}

/// What `withdraw` leaves: the withdrawn ids and the owners of the running
/// ones, which the caller kills after the lock is released.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Retiradas {
    /// Ids of the live rows taken out of the queue.
    pub ids: Vec<String>,
    /// Owner pids of the withdrawn rows that were running.
    pub duenos: Vec<i64>,
}

/// Takes a request's live rows out of the queue under the lock.
pub fn withdraw(gestion: &Path, root: Option<&str>, request_id: &str) -> Result<Retiradas, Error> {
    con_bloqueo(gestion, || {
        let mut filas = leer(gestion)?;
        let antes = filas.clone();
        let ids = crate::cola_estado::retirar(&mut filas, root, request_id);
        let duenos = antes
            .iter()
            .filter(|p| ids.contains(&p.id) && p.estado == "corriendo")
            .filter_map(|p| p.resto.get("dueno").and_then(Value::as_i64))
            .collect();
        escribir(gestion, &filas)?;
        Ok(Retiradas { ids, duenos })
    })
}

/// Puts a red merge on hold (ROJO-ATRIBUIDO) under the lock; `fin` is the
/// hold time. False when the id is not in the queue (nothing is written).
pub fn wait(
    gestion: &Path,
    id: &str,
    main_sha: &str,
    tests: Vec<String>,
    ahora_iso: &str,
) -> Result<bool, Error> {
    con_bloqueo(gestion, || {
        let mut filas = leer(gestion)?;
        let Some(i) = crate::cola_estado::esperar(&mut filas, id, main_sha, tests) else {
            return Ok(false);
        };
        filas[i].resto.insert("fin".into(), Value::from(ahora_iso));
        escribir(gestion, &filas)?;
        Ok(true)
    })
}
