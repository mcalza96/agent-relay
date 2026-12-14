//! `relay lectura decidir` (LECTURA-ACOTADA): the nucleus verdict every
//! harness pre-tool hook calls before a `read`.
//!
//! * `decidir --sesion SID --archivo PATH [--offset N] [--limit M]` asks
//!   [`relay_core::lectura_acotada::decide_read`]: a whole-file read of a
//!   file longer than `[lectura] max_sin_rango` (300 when absent) prints the
//!   `bloqueado:` line; the same range reread unmodified prints it too;
//!   anything else prints nothing. An allowed read is recorded in the
//!   session ledger, so the next identical read is caught.
//!
//! Fail-open by design, like `relay mapa racha`: a missing file, a broken
//! config, an unreadable ledger, or bad usage all print nothing and exit 0,
//! so the guard never blocks a read over infrastructure. The hook blocks
//! only on a `bloqueado:` line on stdout. The state directory is
//! `AGENT_RELAY_LECTURA_DIR` when set, else `~/.agent-relay/lectura`, else
//! the temp dir.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use relay_core::lectura_acotada::{self, ReadDecision, ReadFingerprint, MAX_LINES_WITHOUT_RANGE};

use crate::args::tomar_o_igual as valor;

/// `relay lectura decidir ...`: always 0 (fail-open, see above).
pub fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("decidir") => decidir(&args[1..]),
        _ => 0,
    }
}

/// State directory of the ledgers: `AGENT_RELAY_LECTURA_DIR` wins (the
/// tests pin it), else `~/.agent-relay/lectura`, else the temp dir.
pub(crate) fn dir_estado() -> PathBuf {
    if let Ok(dir) = std::env::var("AGENT_RELAY_LECTURA_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Some(home) = relay_core::entorno::casa() {
        return home.join(".agent-relay").join("lectura");
    }
    std::env::temp_dir().join("agent-relay-lectura")
}

/// Cap for this project: `[lectura] max_sin_rango`, else the nucleus default.
fn tope(cwd: &Path) -> u64 {
    relay_config::proyecto::leer(cwd)
        .ok()
        .and_then(|c| c.lectura)
        .map(|l| l.max_sin_rango)
        .filter(|m| *m > 0)
        .unwrap_or(MAX_LINES_WITHOUT_RANGE)
}

fn parse_num(texto: Option<String>) -> Option<u64> {
    texto?.trim().parse::<u64>().ok()
}

/// Line count of a file, as the nucleus sees it (trailing partial line
/// counts). Byte-based, so binary files cannot break the count.
fn contar_lineas(ruta: &Path) -> Option<u64> {
    let bytes = std::fs::read(ruta).ok()?;
    if bytes.is_empty() {
        return Some(0);
    }
    let saltos = bytes.iter().filter(|b| **b == b'\n').count() as u64;
    Some(saltos + u64::from(*bytes.last().unwrap_or(&b'\n') != b'\n'))
}

fn fingerprint(ruta: &Path, offset: Option<u64>, limit: Option<u64>) -> Option<ReadFingerprint> {
    let meta = std::fs::metadata(ruta).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    Some(ReadFingerprint {
        offset,
        limit,
        mtime_ms,
        size: meta.len(),
    })
}

type Ledger = BTreeMap<String, ReadFingerprint>;

/// The session ledger; a missing or unreadable file is empty (fail-open:
/// the reread check restarts, never blocks).
fn leer_ledger(dir: &Path, sesion: &str) -> Ledger {
    std::fs::read_to_string(relay_engine::mapa::ruta_estado(dir, sesion))
        .ok()
        .and_then(|texto| serde_json::from_str(&texto).ok())
        .unwrap_or_default()
}

/// Persist the ledger atomically (temp file plus rename); a failure only
/// loses this record, never blocks.
fn guardar_ledger(dir: &Path, sesion: &str, ledger: &Ledger) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let ruta = relay_engine::mapa::ruta_estado(dir, sesion);
    let tmp = ruta.with_extension("tmp");
    let Ok(texto) = serde_json::to_string(ledger) else {
        return;
    };
    if std::fs::write(&tmp, texto).is_ok() {
        let _ = std::fs::rename(&tmp, &ruta);
    }
}

/// Cap the ledger so one chatty session cannot grow it without bound.
fn podar(ledger: &mut Ledger) {
    const TOPE: usize = 500;
    const QUEDAN: usize = 400;
    if ledger.len() > TOPE {
        let sobran: Vec<String> = ledger.keys().take(ledger.len() - QUEDAN).cloned().collect();
        for clave in sobran {
            ledger.remove(&clave);
        }
    }
}

fn decidir(args: &[String]) -> i32 {
    let sesion = valor(args, "--sesion").unwrap_or_default();
    let archivo = valor(args, "--archivo").unwrap_or_default();
    if sesion.trim().is_empty() || archivo.trim().is_empty() {
        return 0;
    }
    let offset = parse_num(valor(args, "--offset"));
    let limit = parse_num(valor(args, "--limit"));
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let ruta = if Path::new(&archivo).is_absolute() {
        PathBuf::from(&archivo)
    } else {
        cwd.join(&archivo)
    };
    let Some(actual) = fingerprint(&ruta, offset, limit) else {
        return 0;
    };
    let Some(lineas) = contar_lineas(&ruta) else {
        return 0;
    };
    let dir = dir_estado();
    let mut ledger = leer_ledger(&dir, &sesion);
    let clave = ruta.to_string_lossy().into_owned();
    let previo = ledger.get(&clave);
    let decision = lectura_acotada::decide_read(
        lineas,
        offset.is_some() || limit.is_some(),
        tope(&cwd),
        previo,
        &actual,
    );
    match decision {
        ReadDecision::Allow => {
            ledger.insert(clave, actual);
            podar(&mut ledger);
            guardar_ledger(&dir, &sesion, &ledger);
        }
        _ => {
            if let Some(mensaje) = lectura_acotada::describe_rejection(decision, &clave, lineas) {
                println!("{mensaje}");
            }
        }
    }
    0
}
