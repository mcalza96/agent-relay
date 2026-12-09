//! The opencode `Harness`: lookup, busyness and delivery over its store.
//!
//! Ports the wake surface of `adapters/opencode/harness.py::Opencode`
//! (`encontrar`, `estado`/`_ocupada`, `enviar`, `compactar`,
//! `compacto_desde`) and the failed-turn probe (`sesion_fallida`, over
//! [`crate::sesion::Opencode::ultimo_fallo`]). The engine wakes through
//! this one entry point instead of the Python port.
//!
//! The prompt goes through [`ApiOpencode`]: the live [`CliApi`] shells
//! `opencode api ...` (what `wakeup/sessions.py::api` runs; the CLI itself
//! talks HTTP to the service, so the fake doubles that CLI surface).
//! Tests inject the [`crate::testkit`] double. No `std::env` here: the
//! binary path arrives injected ([`crate::lanzar_opencode::binario`]
//! resolves it from the environment seam).

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::sesion::{Estado, ObservarSesion, Opencode};
use crate::Harness;

/// What the prompt/compact calls can report.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The `opencode api ...` CLI failed (stderr or exit code).
    #[error("opencode api {operacion}: {detalle}")]
    Api {
        operacion: &'static str,
        detalle: String,
    },
}

/// The prompt surface the harness drives: `session.prompt` wakes a dev,
/// `session.compact` compacts one. One seam for both so tests double the
/// service once (the Python port drove both through `_api`).
pub trait ApiOpencode {
    /// Queue `texto` on `sesion` (`session.prompt`, `delivery: queue`).
    ///
    /// # Errors
    /// [`Error::Api`] when the service call fails (quota included: the
    /// harness reads that as unsent, never as delivered).
    fn prompt(&mut self, sesion: &str, texto: &str) -> Result<(), Error>;

    /// Compact `sesion` (`session.compact`, `delivery: queue`).
    ///
    /// # Errors
    /// [`Error::Api`] when the service call fails.
    fn compactar(&mut self, sesion: &str) -> Result<(), Error>;
}

/// The live service: the `opencode api ...` CLI (`wakeup/sessions.py::api`).
#[derive(Debug, Clone)]
pub struct CliApi {
    binario: PathBuf,
}

impl CliApi {
    /// Calls go to `binario` (`opencode` on `PATH` in production).
    #[must_use]
    pub fn nuevo(binario: impl Into<PathBuf>) -> Self {
        Self {
            binario: binario.into(),
        }
    }

    fn llamar(
        &self,
        operacion: &'static str,
        sesion: &str,
        datos: &serde_json::Value,
    ) -> Result<(), Error> {
        let salida = std::process::Command::new(&self.binario)
            .args(["api", operacion])
            .arg(format!("sessionID={sesion}"))
            .arg("--data")
            .arg(datos.to_string())
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| Error::Api {
                operacion,
                detalle: e.to_string(),
            })?;
        if !salida.status.success() {
            let err = String::from_utf8_lossy(&salida.stderr).trim().to_string();
            return Err(Error::Api {
                operacion,
                detalle: if err.is_empty() {
                    format!("{}", salida.status)
                } else {
                    format!("{operacion}: {err}")
                },
            });
        }
        // `sessions.api` always parses stdout as JSON: a 0 that answers
        // garbage is a failure, not a delivery.
        let cuerpo: serde_json::Value =
            serde_json::from_slice(&salida.stdout).map_err(|e| Error::Api {
                operacion,
                detalle: format!("{operacion}: respuesta no JSON ({e})"),
            })?;
        if !cuerpo.is_object() {
            return Err(Error::Api {
                operacion,
                detalle: format!("{operacion}: respuesta no objeto"),
            });
        }
        Ok(())
    }
}

impl ApiOpencode for CliApi {
    fn prompt(&mut self, sesion: &str, texto: &str) -> Result<(), Error> {
        self.llamar(
            "session.prompt",
            sesion,
            &serde_json::json!({"text": texto, "delivery": "queue"}),
        )
    }

    fn compactar(&mut self, sesion: &str) -> Result<(), Error> {
        self.llamar(
            "session.compact",
            sesion,
            &serde_json::json!({"delivery": "queue"}),
        )
    }
}

/// Name of the session registry inside an inbox root (mirrors
/// `relay-avisos::identidad::REGISTRO_SESIONES`; the harness owns no registry
/// type, it only reads the bindings the engine wrote).
const REGISTRO_SESIONES: &str = ".pm-sessions.json";

/// The opencode adapter of [`Harness`]: store reads plus the prompt seam.
///
/// Mailbox bindings come from data (the registry the engine keeps), never
/// from a scan: [`con_registro`](Self::con_registro) loads them, tests
/// preload them with [`con_sesion`](Self::con_sesion). A binding counts
/// only while the store still shows a live top-level session (ports
/// `sessions.current` + `eligible`, minus the checkout-home check, which
/// needs the repo topology the engine owns).
pub struct OpencodeHarness {
    tienda: Opencode,
    api: Box<dyn ApiOpencode>,
    buzones: HashMap<String, String>,
    no_despertables: HashSet<String>,
}

impl OpencodeHarness {
    /// Observes `tienda`, delivers through `api`.
    #[must_use]
    pub fn nuevo(tienda: Opencode, api: Box<dyn ApiOpencode>) -> Self {
        Self {
            tienda,
            api,
            buzones: HashMap::new(),
            no_despertables: HashSet::new(),
        }
    }

    /// Binds `buzon` to `sesion` (what `encontrar_sesion` returns).
    pub fn con_sesion(mut self, buzon: &str, sesion: &str) -> Self {
        self.buzones.insert(buzon.to_string(), sesion.to_string());
        self
    }

    /// Marks `sesion` as not wakeable (interactive opt-out).
    pub fn con_no_despertable(mut self, sesion: &str) -> Self {
        self.no_despertables.insert(sesion.to_string());
        self
    }

    /// Bindings from the registry at `inbox/.pm-sessions.json`: entries
    /// with an id, not being created, for this harness. A missing or
    /// unreadable registry binds nothing (fail-closed).
    #[must_use]
    pub fn con_registro(mut self, inbox: &Path) -> Self {
        let texto = std::fs::read_to_string(inbox.join(REGISTRO_SESIONES)).unwrap_or_default();
        let registro: serde_json::Value = serde_json::from_str(&texto).unwrap_or_default();
        if let Some(objeto) = registro.as_object() {
            for (buzon, entrada) in objeto {
                let id = entrada.get("id").and_then(serde_json::Value::as_str);
                let creando = entrada
                    .get("creating")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let ajeno = entrada
                    .get("harness")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|h| h != "opencode");
                if let Some(sid) = id.filter(|s| !s.is_empty()) {
                    if !creando && !ajeno {
                        self.buzones.insert(buzon.clone(), sid.to_string());
                    }
                }
            }
        }
        self
    }

    /// The registry hit counts only while the store shows a live top-level
    /// session (archived rows and dev rows with a parent never wake).
    fn vigente(&self, sesion: &str) -> bool {
        let Ok(db) = rusqlite::Connection::open_with_flags(
            self.tienda.ruta(),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        ) else {
            return false;
        };
        db.query_row(
            "select 1 from session_v2 where id = ?1 and parent_id is null \
             and time_archived is null",
            [sesion],
            |_| Ok(()),
        )
        .is_ok()
    }
}

impl Harness for OpencodeHarness {
    fn encontrar_sesion(&self, buzon: &str) -> Option<String> {
        let sid = self.buzones.get(buzon)?.clone();
        self.vigente(&sid).then_some(sid)
    }

    fn ocupada(&self, sesion: &str) -> bool {
        matches!(self.tienda.estado(sesion), Ok(Estado::Ocupada))
    }

    fn despertable(&self, sesion: &str) -> bool {
        !self.no_despertables.contains(sesion)
    }

    /// Ports `enviar`: a dead, unknown or busy session never sends; quota
    /// and service errors read as unsent (the engine retries next round).
    /// The Python port raised non-quota errors; the bool seam has no raise,
    /// so every failure is a `false` here.
    fn entregar(&mut self, sesion: &str, aviso: &str) -> bool {
        if !matches!(self.tienda.estado(sesion), Ok(Estado::Inactiva)) {
            return false;
        }
        self.api.prompt(sesion, aviso).is_ok()
    }

    /// Ports `compacto_desde`: whether a compaction row for `sesion` is
    /// newer than `ts`. `None` when the store cannot tell (missing table
    /// included, mirroring the `OperationalError → None` arm).
    fn compacto_desde(&self, sesion: &str, ts: f64) -> Option<bool> {
        let db = rusqlite::Connection::open_with_flags(
            self.tienda.ruta(),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .ok()?;
        let max: Option<f64> = db
            .query_row(
                "select max(time_created) from session_message \
                 where session_id = ?1 and type = 'compaction'",
                [sesion],
                |f| f.get(0),
            )
            .ok()?;
        Some(max.is_some_and(|m| m > ts))
    }

    fn sesion_fallida(&self, sesion: &str) -> Option<String> {
        self.tienda.ultimo_fallo(sesion)
    }
}
