//! MOTOR-SIN-PASADA T1: the motor's event wake.
//!
//! Between periodic passes the motor polls each registered `eventos.db`
//! for order events past its cursor — a rowid range scan, O(new rows) —
//! and runs a pass scoped to the tickets they name ([`Alcance`]). With no
//! new order events nothing runs: no subprocess, no receipt read.
//!
//! The cursor lives in memory: a restarted motor starts with a full pass,
//! which covers everything before it, and then reads only what follows.

use relay_config::{leer_registro, raiz_inbox};
use rusqlite::Connection;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Tickets an event-scoped pass may touch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Alcance(pub BTreeSet<String>);

impl Alcance {
    /// Whether receipt `id` (with its JSON `datos`) is in scope: its
    /// `ticket` field, else the id up to the first `--`.
    #[must_use]
    pub fn incluye(&self, id: &str, datos: &Value) -> bool {
        self.0.contains(ticket_de(id, datos))
    }
}

/// Ticket of receipt `id`: the `ticket` field, else the id's prefix.
#[must_use]
pub fn ticket_de<'a>(id: &'a str, datos: &'a Value) -> &'a str {
    datos
        .get("ticket")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| id.split("--").next().unwrap_or(id))
}

/// One project with new order events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Novedad {
    /// Gestion folder.
    pub gestion: PathBuf,
    /// Project repo.
    pub repo: String,
    /// Tickets the new events name.
    pub alcance: Alcance,
}

/// Event cursors, one per gestion, with the open read connections.
#[derive(Default)]
pub struct Cursores {
    cursor: BTreeMap<PathBuf, i64>,
    bases: BTreeMap<PathBuf, Connection>,
}

impl Cursores {
    /// Empty cursors: the first look at each gestion only sets its cursor.
    #[must_use]
    pub fn nuevo() -> Self {
        Self::default()
    }

    /// Moves every known cursor to the log's end, before a full pass:
    /// that pass covers what came before, so no scoped pass repeats it.
    pub fn al_dia(&mut self, casa: &Path) {
        for (gestion, _) in proyectos(casa) {
            if let Some(base) = abrir(&mut self.bases, &gestion) {
                if let Ok(id) = relay_log::ultimo_id_evento(base) {
                    self.cursor.insert(gestion, id);
                }
            }
        }
    }

    /// The earliest `vence_ts` at or before `ahora` among the projects
    /// (MOTOR-TIEMPO-DATOS): the next wake-up is `min(vence_ts)`, so the
    /// full pass runs when it arrives, not on a fixed clock. A database that
    /// cannot be read counts as nothing due.
    pub fn vencido(&mut self, casa: &Path, ahora: i64) -> Option<i64> {
        let mut salida: Option<i64> = None;
        for (gestion, _) in proyectos(casa) {
            let Some(base) = abrir(&mut self.bases, &gestion) else {
                continue;
            };
            if let Ok(Some(min)) = relay_log::compromiso::min_vence(base) {
                if min <= ahora {
                    salida = Some(salida.map_or(min, |m| m.min(min)));
                }
            }
        }
        salida
    }

    /// Object of the earliest commitment due at `ahora` across the
    /// projects (PASADA-CUENTA-REAL): the object whose expiry woke the
    /// pass, for the motor log line. A database that cannot be read
    /// counts as nothing due, like [`Self::vencido`].
    pub fn vencido_objeto(&mut self, casa: &Path, ahora: i64) -> Option<String> {
        for (gestion, _) in proyectos(casa) {
            let Some(base) = abrir(&mut self.bases, &gestion) else {
                continue;
            };
            if let Ok(objeto) = relay_log::compromiso::vencido_objeto(base, ahora) {
                if objeto.is_some() {
                    return objeto;
                }
            }
        }
        None
    }

    /// Projects with order events past their cursor, advancing it. A
    /// gestion seen for the first time only sets its cursor; a database
    /// that cannot be read is skipped (the periodic pass still covers it).
    pub fn novedades(&mut self, casa: &Path) -> Vec<Novedad> {
        let mut salida = Vec::new();
        for (gestion, repo) in proyectos(casa) {
            let previo = self.cursor.get(&gestion).copied();
            let Some(base) = abrir(&mut self.bases, &gestion) else {
                continue;
            };
            let Some(desde) = previo else {
                if let Ok(id) = relay_log::ultimo_id_evento(base) {
                    self.cursor.insert(gestion, id);
                }
                continue;
            };
            let Ok((hasta, tickets)) = relay_log::tickets_desde(base, desde) else {
                continue;
            };
            self.cursor.insert(gestion.clone(), hasta);
            if !tickets.is_empty() {
                salida.push(Novedad {
                    gestion,
                    repo,
                    alcance: Alcance(tickets),
                });
            }
        }
        salida
    }
}

/// The cached read connection of `gestion`, opened on first use; a
/// missing database opens nothing (and creates nothing).
fn abrir<'b>(
    bases: &'b mut BTreeMap<PathBuf, Connection>,
    gestion: &Path,
) -> Option<&'b Connection> {
    if !bases.contains_key(gestion) {
        let ruta = relay_log::ruta_db(&raiz_inbox(gestion));
        if !ruta.is_file() {
            return None;
        }
        let base = relay_log::conectar(&ruta).ok()?;
        bases.insert(gestion.to_path_buf(), base);
    }
    bases.get(gestion)
}

/// Registered, present, unpaused projects: `(gestion, repo)`.
fn proyectos(casa: &Path) -> Vec<(PathBuf, String)> {
    let Ok(registro) = leer_registro(&casa.join("proyectos.toml")) else {
        return Vec::new();
    };
    registro
        .lista()
        .into_iter()
        .filter(|e| Path::new(&e.repo).is_dir() && !registro.pausada(&e.gestion))
        .map(|e| (PathBuf::from(&e.gestion), e.repo.clone()))
        .collect()
}
