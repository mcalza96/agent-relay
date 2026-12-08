//! Session observation: whether a dev session finished (`_idle` in Python).
//!
//! The nucleus asks one question before it integrates, closes or discards a
//! delivery: did the dev's session end? Each harness answers with [`Estado`];
//! the rule that turns the answer into "go on" or "stop" lives in
//! [`exigir_terminada`] and never names a harness.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use relay_core::entorno::Entorno;
use rusqlite::{Connection, OpenFlags, OptionalExtension};

/// What the harness sees of one session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Estado {
    /// Gone, archived, or never registered by the harness.
    Muerta,
    /// Alive and waiting: its last turn ended.
    Inactiva,
    /// A turn is running right now.
    Ocupada,
}

/// Why a session could not be observed (the store is missing or unreadable).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoObservada(pub String);

/// Reads session state from a harness store.
pub trait ObservarSesion {
    /// State of `sesion`, or why it cannot be observed.
    ///
    /// # Errors
    /// [`NoObservada`] when the store cannot answer (missing or broken).
    fn estado(&self, sesion: &str) -> Result<Estado, NoObservada>;
}

/// opencode keeps its sessions in a SQLite file (`session_v2`).
#[derive(Debug, Clone)]
pub struct Opencode {
    db: PathBuf,
}

impl Opencode {
    /// Store at `db`.
    #[must_use]
    pub fn en(db: impl Into<PathBuf>) -> Self {
        Self { db: db.into() }
    }

    /// Path of the store.
    #[must_use]
    pub fn ruta(&self) -> &Path {
        &self.db
    }

    /// Store the running opencode uses: `$OPENCODE_DB`, else
    /// `~/.local/share/opencode/opencode.db`. `None` without a home.
    pub fn del_entorno(entorno: &dyn Entorno) -> Option<Self> {
        if let Some(db) = entorno.var("OPENCODE_DB").filter(|v| !v.is_empty()) {
            return Some(Self::en(db));
        }
        let casa = entorno.var("HOME").filter(|v| !v.is_empty())?;
        Some(Self::en(
            Path::new(&casa).join(".local/share/opencode/opencode.db"),
        ))
    }
}

impl Opencode {
    /// Is any live session whose title carries `[request]` running a turn?
    /// Devs are titled `dev <ticket> [<request id>]`, so the request finds
    /// its session without the receipt naming it.
    ///
    /// # Errors
    /// [`NoObservada`] when the store is missing or unreadable.
    pub fn pedido_ocupado(&self, pedido: &str) -> Result<bool, NoObservada> {
        if !self.db.is_file() {
            return Err(NoObservada(format!(
                "sin base de opencode en {}",
                self.db.display()
            )));
        }
        let db = Connection::open_with_flags(&self.db, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| NoObservada(format!("sesion no observada por el puerto: {e}")))?;
        let _ = db.busy_timeout(std::time::Duration::from_secs(60));
        let patron = format!("%[{pedido}]%");
        db.query_row(
            "select count(*) from session_v2 where title like ?1 and time_archived is null \
             and coalesce(time_busy, 0) > coalesce(time_idle, 0)",
            [patron],
            |f| f.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .map_err(|e| NoObservada(format!("sesion no observada por el puerto: {e}")))
    }
}

impl ObservarSesion for Opencode {
    fn estado(&self, sesion: &str) -> Result<Estado, NoObservada> {
        if !self.db.is_file() {
            return Err(NoObservada(format!(
                "sin base de opencode en {}",
                self.db.display()
            )));
        }
        let db = Connection::open_with_flags(&self.db, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| NoObservada(format!("sesion no observada por el puerto: {e}")))?;
        let _ = db.busy_timeout(std::time::Duration::from_secs(60));
        let fila = db
            .query_row(
                "select time_archived, time_busy, time_idle from session_v2 where id = ?1",
                [sesion],
                |f| {
                    Ok((
                        f.get::<_, Option<i64>>(0)?,
                        f.get::<_, Option<i64>>(1)?,
                        f.get::<_, Option<i64>>(2)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| NoObservada(format!("sesion no observada por el puerto: {e}")))?;
        Ok(match fila {
            None | Some((Some(_), _, _)) => Estado::Muerta,
            Some((None, ocupada, libre)) if ocupada.unwrap_or(0) > libre.unwrap_or(0) => {
                Estado::Ocupada
            }
            Some(_) => Estado::Inactiva,
        })
    }
}

/// The `_idle` rule: `Ok` when the dev's session is over.
///
/// `entregado` means the receipt is delivered over the worktree's clean HEAD
/// (the work is done; only the report may still be written). `procesado`
/// means the reap already handled the session. A session the store cannot
/// see proves nothing unless one of those holds. A busy session always stops
/// the command: interrupting it needs the harness service, which the native
/// path does not drive yet, so the caller repeats once the turn ends.
///
/// # Errors
/// The message for the PM when the session may still be working.
pub fn exigir_terminada(
    puerto: &dyn ObservarSesion,
    sesion: &str,
    entregado: bool,
    procesado: bool,
) -> Result<(), String> {
    match puerto.estado(sesion) {
        Ok(Estado::Muerta | Estado::Inactiva) => Ok(()),
        Ok(Estado::Ocupada) => Err(if entregado {
            "la sesión del dev sigue ocupada tras entregar: repite cuando termine su turno".into()
        } else {
            "la sesión no está observada como terminada/idle".into()
        }),
        Err(_) if entregado || procesado => Ok(()),
        Err(NoObservada(motivo)) => Err(format!(
            "la sesión no está observada como terminada/idle ({motivo})"
        )),
    }
}
