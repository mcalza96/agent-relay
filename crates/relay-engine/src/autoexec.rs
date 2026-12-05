//! Self-update on binary change (RUST-50, family M).
//!
//! On every tick the daemon compares its own hash with the saved one; when
//! it changed, it re-execs itself so the running code is always the
//! installed one. The state file lives next to the motor state, never in
//! the checkout.

use sha2::{Digest, Sha256};
use std::path::Path;

/// Saved identity of the running binary.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Huella {
    /// Hex SHA-256 of the binary bytes.
    pub sha: String,
}

/// SHA-256 of a file, hex; `None` unreadable.
#[must_use]
pub fn hash_de(camino: &Path) -> Option<String> {
    let bytes = std::fs::read(camino).ok()?;
    let mut hex = String::with_capacity(64);
    for b in Sha256::digest(&bytes) {
        hex.push_str(&format!("{b:02x}"));
    }
    Some(hex)
}

/// Saved fingerprint, or `None` on first run or corrupt file.
#[must_use]
pub fn leer_huella(camino: &Path) -> Option<Huella> {
    let texto = std::fs::read_to_string(camino).ok()?;
    serde_json::from_str(&texto).ok()
}

/// Atomic save; a failure never stops the tick.
pub fn guardar_huella(camino: &Path, huella: &Huella) {
    if let Some(padre) = camino.parent() {
        if std::fs::create_dir_all(padre).is_err() {
            return;
        }
    }
    let tmp = camino.with_extension("tmp");
    if let Ok(texto) = serde_json::to_string(huella) {
        if std::fs::write(&tmp, texto).is_ok() {
            let _ = std::fs::rename(&tmp, camino);
        }
    }
}

/// Whether the binary at `exe` differs from the saved fingerprint.
///
/// First run (no saved fingerprint) saves and keeps going: there is
/// nothing to re-exec into yet.
pub fn debe_autoexec(exe: &Path, estado: &Path) -> bool {
    let Some(sha) = hash_de(exe) else {
        return false;
    };
    match leer_huella(estado) {
        None => {
            guardar_huella(estado, &Huella { sha });
            false
        }
        Some(guardada) => {
            if guardada.sha == sha {
                false
            } else {
                guardar_huella(estado, &Huella { sha });
                true
            }
        }
    }
}
