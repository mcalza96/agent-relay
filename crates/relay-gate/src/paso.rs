#![forbid(unsafe_code)]
//! GATE-PASO: the queue moves by events, no process waits on it.
//!
//! One step claims every queued row the slots allow and launches its child
//! detached, then returns. It runs when a row is queued, when a child
//! finishes (the child itself calls it) and on each motor tick as the
//! backstop. Nothing loops, sleeps or polls: with no gate running the queue
//! costs nothing. The launcher is injected so tests never spawn.

use std::path::Path;

use serde_json::Value;

use crate::cola::Entrada;
use crate::cola_io;
use crate::Error;

/// Suites at once when the machine config sets none.
pub const CONCURRENCIA_DEFECTO: usize = 2;
/// Extra delivery lane when the machine config sets none.
pub const CARRIL_DEFECTO: i64 = 1;

/// Slots of one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cupo {
    /// Suites at once.
    pub concurrencia: usize,
    /// Extra lane reserved for deliveries.
    pub carril: usize,
    /// Deliveries before merges (high load).
    pub entregas_primero: bool,
}

impl Cupo {
    /// The configured slots, narrowed to one gate with no extra lane and
    /// deliveries first when the 1-minute load exceeds the CPU count
    /// (GATE-ADMISION-CARGA).
    #[must_use]
    pub fn con_carga(concurrencia: usize, carril: usize, carga: Option<f64>, cpus: usize) -> Self {
        let alta = carga.is_some_and(|c| c > cpus.max(1) as f64);
        if alta {
            Cupo {
                concurrencia: 1,
                carril: 0,
                entregas_primero: true,
            }
        } else {
            Cupo {
                concurrencia: concurrencia.max(1),
                carril,
                entregas_primero: false,
            }
        }
    }
}

/// `[topes]` of the machine `config.toml` under `casa`: `(concurrencia,
/// carril)`. Missing file, table, key or a bad value: the defaults (the
/// same rule `core.thresholds` applies).
#[must_use]
pub fn topes(casa: &Path) -> (usize, usize) {
    let tabla = std::fs::read_to_string(casa.join("config.toml"))
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|t| t.get("topes").and_then(toml::Value::as_table).cloned());
    let entero = |k: &str| {
        tabla
            .as_ref()
            .and_then(|t| t.get(k))
            .and_then(toml::Value::as_integer)
    };
    let concurrencia = entero("gate_concurrencia")
        .filter(|n| *n >= 1)
        .map_or(CONCURRENCIA_DEFECTO, |n| n as usize);
    let carril = crate::carriles::cupo(entero("gate_carril_entrega"), CARRIL_DEFECTO) as usize;
    (concurrencia, carril)
}

/// Launches the child of a claimed row; returns its pid.
pub trait Lanzador {
    /// Starts `gate_cola ejecutar <gestion> <id>` detached.
    fn lanzar(&mut self, gestion: &Path, fila: &Entrada) -> Result<u32, String>;
}

/// What one step did: rows launched (`id`, pid) and rows it could not
/// launch (`id`, reason). An unlaunched row stays `corriendo` with no live
/// owner, so the orphan harvest retries it once and then tells the PM.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Paso {
    /// Rows whose child started.
    pub lanzados: Vec<(String, u32)>,
    /// Rows whose child could not start.
    pub fallidos: Vec<(String, String)>,
}

/// Claims and launches until no slot or no queued row is left.
///
/// `yo` is this step's pid: it owns a claimed row only until the child's
/// pid is written, so the row never looks orphaned in between.
pub fn paso(
    gestion: &Path,
    cupo: Cupo,
    lanzador: &mut dyn Lanzador,
    yo: i64,
) -> Result<Paso, Error> {
    let mut hecho = Paso::default();
    while let Some(fila) = cola_io::claim(
        gestion,
        cupo.concurrencia,
        cupo.carril,
        cupo.entregas_primero,
        yo,
    )? {
        match lanzador.lanzar(gestion, &fila) {
            Ok(pid) => {
                cola_io::anotar_dueno(gestion, &fila.id, pid)?;
                hecho.lanzados.push((fila.id, pid));
            }
            Err(motivo) => {
                hecho.fallidos.push((fila.id, motivo));
                break;
            }
        }
    }
    Ok(hecho)
}

/// Log of a row's child: named by the root of its retry chain so a retry
/// appends to the same file (GATE-STDERR-HIJO).
#[must_use]
pub fn nombre_log(fila: &Entrada) -> String {
    let sha = fila
        .sha
        .as_deref()
        .filter(|s| !s.is_empty())
        .map_or("sin-sha", |s| &s[..s.len().min(12)]);
    let raiz = fila
        .resto
        .get("reencolado_de")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(&fila.id);
    format!("{sha}-{raiz}.log")
}
