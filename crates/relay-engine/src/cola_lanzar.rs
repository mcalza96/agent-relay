//! Launch queue (RUST-52): the open-request chokepoint and the machine quota.
//!
//! `pedido_abierto` decides whether a ticket is already queued (one ticket is
//! never enqueued twice); `puede_lanzar` is the fair-share quota from
//! `records.puede_lanzar`. Both are pure over caller-resolved inputs: the
//! motor state of each entry comes from `messaging.store` in Python and from
//! the file-visible subset in the native gather.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

/// Motor states, as `messaging.store.ESTADOS` plus the legacy readers.
pub const ABIERTOS: &[&str] = &["lanzado", "en_gate", "encolado", "bloqueado"];
/// Receipt states: only open without `--retry`.
pub const CON_RECIBO: &[&str] = &[
    "entregado",
    "integrado",
    "registrado",
    "firmado",
    "mergeado",
    "cerrado",
    "descartado",
    "superseded",
    "excepcion",
];
/// States with a PR (`messaging.store.CON_PR`): a request without a line
/// stops blocking its Files once its PR exists (PR-SIN-LINEA-ABIERTA-YA-NO-FRENA).
pub const CON_PR: &[&str] = &["registrado", "firmado", "mergeado"];
/// Terminal motor states.
pub const TERMINALES: &[&str] = &["cerrado", "sin_entrega", "descartado", "superseded"];
/// Legacy reader states, still open.
pub const LEGADO: &[&str] = &["vivo", "desconocido"];

/// Motor states that keep a request alive for derivation (`records.VIVOS`
/// plus the legacy readers, like `core.records.vivo`).
pub const VIVOS: &[&str] = &["lanzado", "en_gate", "vivo", "desconocido"];
/// Default machine quota (`core.thresholds.cupo_maquina`).
pub const CUPO_MAQUINA: u64 = 12;

/// One queue entry with its resolved motor state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntradaCola {
    /// Request id.
    pub id: String,
    /// Ticket it was enqueued for, if any.
    pub ticket: Option<String>,
    /// Resolved motor state (`store.estado_recibo` or the file-visible subset).
    pub estado: String,
}

/// Whether a request in `estado` still blocks its ticket (`store.abierto`).
#[must_use]
pub fn abierto(estado: &str, retry: bool) -> bool {
    if TERMINALES.contains(&estado) {
        return false;
    }
    ABIERTOS.contains(&estado)
        || LEGADO.contains(&estado)
        || (!retry && CON_RECIBO.contains(&estado))
}

/// Id of the first open request for `ticket`, like `launch_queue.pedido_abierto`.
///
/// Queue files come first (sorted, as the glob), then the launch log; the
/// first open entry wins. Callers pre-filter `.blocked` files when retrying.
#[must_use]
pub fn pedido_abierto(
    cola: &[EntradaCola],
    registros: &[EntradaCola],
    ticket: &str,
    retry: bool,
) -> Option<String> {
    for e in cola.iter().chain(registros.iter()) {
        if e.ticket.as_deref() == Some(ticket) && abierto(&e.estado, retry) {
            return Some(e.id.clone());
        }
    }
    None
}

/// One gestion for the fair-share quota.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CupoEntrada {
    /// Gestion path (realpath-compared, like Python).
    pub gestion: String,
    /// Display name (`_nombre_proyecto`).
    pub nombre: String,
    /// Live devs counted for this gestion.
    pub vivos: u64,
    /// Whether another gestion's sweep still reports demand.
    pub demanda: bool,
}

/// Fair share over the machine quota (`records.puede_lanzar`).
///
/// `(puede, motivo)`: full machine or a fair share held by another gestion
/// with demand shuts every ticket with the same Spanish messages.
/// Contract: `entradas` always includes `yo` (both feeders count it); without
/// it the quota cannot bind and the answer is open, like an idle gestion.
#[must_use]
pub fn puede_lanzar(yo: &str, tope: u64, entradas: &[CupoEntrada]) -> (bool, Option<String>) {
    let gestiones: Vec<&CupoEntrada> = if entradas.iter().any(|e| e.gestion == yo) {
        entradas.iter().collect()
    } else {
        return (true, None);
    };
    let parte = crate::cupo::parte_justa(usize::try_from(tope).unwrap_or(usize::MAX));
    let total: u64 = gestiones.iter().map(|e| e.vivos).sum();
    if total >= tope {
        return (false, Some(format!("sin cupo de máquina ({total}/{tope})")));
    }
    let propios = gestiones
        .iter()
        .find(|e| e.gestion == yo)
        .map_or(0, |e| e.vivos);
    if (propios as f64) < parte {
        return (true, None);
    }
    for otra in gestiones {
        if otra.gestion == yo {
            continue;
        }
        if (otra.vivos as f64) < parte && otra.demanda {
            return (
                false,
                Some(format!(
                    "parte justa llena ({}/{}) y {} espera",
                    num(propios),
                    num_f(parte),
                    otra.nombre
                )),
            );
        }
    }
    (true, None)
}

fn num(n: u64) -> String {
    n.to_string()
}

fn num_f(f: f64) -> String {
    if f == f.trunc() && f.abs() < 1e15 {
        format!("{}", f as i64)
    } else {
        format!("{f}")
    }
}
