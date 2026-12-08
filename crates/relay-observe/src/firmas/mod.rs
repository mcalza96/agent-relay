//! Friction signatures (RUST-84B): native port of `scripts/core/signatures.py`.
//!
//! Each detector takes drained events (or already archived rows) and returns
//! a list of [`Firma`]. The key is the abstract shape in AWM style (class +
//! normalized key: worktree paths become `<wt>`, observations become
//! `sha1(output)[:8]` for repetition), never the session: two sessions with
//! the same friction aggregate under one key.
//!
//! Detectors (PLAN F2 + DREAM-PODA):
//!
//! - [`repeticion`]: same action + same observation over a threshold
//!   (StuckDetector scenario 1). Waiting commands do not count.
//! - [`error_herramienta`]: the tool failed (error state) or misuse
//!   (non-zero exit with usage output); key = tool + kind. It absorbs
//!   `uso_cli`, which no longer exists as a separate class.
//! - [`error_turno`]: the turn died with `data.error`; key = error type.
//! - [`bloqueo_guard`]: lines of `inbox/.bloqueos.log` for the session that
//!   are not background work. Only re-offense (n≥2); the first time is
//!   counted by [`bloqueo_primera_vez`] (0/1 per session, the package sums).
//! - [`compactacion`]: count of rows with type `compaction`.
//!
//! The wire format keeps the Python keys (`clase`, `clave`, `n`,
//! `evidencia`): the `signatures` bridge returns these objects to
//! `session_archive`, which archives them unchanged.
#![forbid(unsafe_code)]

pub mod bloqueo;
pub mod detectores;
pub mod eventos;
mod sha1;
pub mod texto;

pub use bloqueo::{
    bloqueo_guard, bloqueo_no_parsean, bloqueo_primera_vez, linea_bloqueo, REGLAS_GUARD,
};
pub use detectores::{compactacion, error_herramienta, error_turno, repeticion};
pub use eventos::{clave_cli, herramienta_evento, salida_de, tipo_herramienta};
pub use texto::{normalizar_clave_bloqueo, normalizar_comando, obs_id};

use serde_json::{Map, Value};

/// One friction signature: class + abstract key + count + examples.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Firma {
    /// Detector class (`repeticion`, `error_herramienta`, ...).
    pub clase: String,
    /// Abstract shape (never carries the session id).
    pub clave: String,
    /// How many events/lines aggregate under the key.
    pub n: usize,
    /// Up to 3 examples (normalized commands or outputs).
    pub evidencia: Vec<String>,
}

impl Firma {
    /// Builds one signature from its four fields.
    pub fn nueva(clase: &str, clave: String, n: usize, evidencia: Vec<String>) -> Firma {
        Firma {
            clase: clase.to_string(),
            clave,
            n,
            evidencia,
        }
    }

    /// Wire rendering with the Python keys (`clase`, `clave`, `n`,
    /// `evidencia`): the bridge returns these unchanged to
    /// `session_archive`.
    pub fn json(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("clase".to_string(), Value::from(self.clase.clone()));
        obj.insert("clave".to_string(), Value::from(self.clave.clone()));
        obj.insert("n".to_string(), Value::from(self.n as u64));
        obj.insert(
            "evidencia".to_string(),
            Value::Array(self.evidencia.iter().cloned().map(Value::from).collect()),
        );
        Value::Object(obj)
    }
}
