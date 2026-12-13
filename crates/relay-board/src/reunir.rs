//! One board evaluation: rows, receipts, launches, verdicts.
//!
//! The CLI gathers the files (STATUS rows, `.delivery` receipts, the launch
//! records, the gate queue) and the git verdicts (`en_main`); this module
//! joins them and runs [`crate::derivar::derivar`] once per ticket. No
//! `std::env`, no clock, no git here: everything arrives as data.
//!
//! FUENTE-UNICA-S6: `Cierra:` trailers no longer close tickets (the trailer
//! mechanism is dead: no writer left). Closure comes from the receipts, the
//! hand decisions and the forge `pr_closed` verdict only.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::derivar::{derivar, Entrega, Lanzamiento};
use crate::filas::{self, estado_de};

/// A receipt with its ticket and precomputed `en_main`.
pub struct Recibo {
    /// Request id.
    pub id: String,
    /// Owning ticket (`datos.ticket` or the id prefix).
    pub ticket: String,
    /// The raw receipt.
    pub datos: serde_json::Value,
    /// Whether the delivery is already in `origin/main`.
    pub en_main: bool,
}

/// One hand decision as the derivation consumes it (`ticket.decidido`
/// events, FUENTE-UNICA step 2): the decided state, its note and the
/// decision date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    /// Decided state (`deferred`, `dropped`, `returned`, or the derived
    /// state a reactivation returns to).
    pub estado: String,
    /// The reason given with the decision.
    pub nota: String,
    /// Decision timestamp (RFC 3339 or the board date stamp).
    pub fecha: String,
}

/// Everything `migrar`/`sincronizar`/`filas_derivadas` need, gathered once.
pub struct Tablero {
    /// `(ruta, índice, celdas)` over live `STATUS.md`.
    pub filas: Vec<(PathBuf, usize, Vec<String>)>,
    /// Latest hand decision per ticket (`ticket.decidido` events); the
    /// written state a decision carries wins over the State cell, which
    /// the generated view merely renders.
    pub decisiones: BTreeMap<String, Decision>,
    /// Receipts by request id.
    pub recibos: BTreeMap<String, Recibo>,
    /// Launch records (raw receipts carrying a session).
    pub lanzamientos: Vec<serde_json::Value>,
    /// Ids of live launches (`records.vivo`, outside).
    pub vivos: BTreeSet<String>,
}

/// Launch records ([`relay_log::lanzamientos_todos`], FUENTE-UNICA-S6):
/// the table row overlaid on the frozen log line per id, so a writer-created
/// base missing the legacy rows still sees the file's launch fields.
pub fn leer_lanzamientos(inbox: &Path) -> Vec<serde_json::Value> {
    relay_log::lanzamientos_todos(
        relay_log::connect_if_present(&relay_log::ruta_db(inbox)).as_ref(),
        inbox,
    )
}

/// Read every receipt: the table answers when it exists, the files
/// otherwise. The launch log stays file-side (step 6 owns it).
pub fn leer_recibos(inbox: &Path) -> BTreeMap<String, serde_json::Value> {
    let db = inbox.join(".relay").join("eventos.db");
    let base = db
        .is_file()
        .then(|| relay_log::conectar(&db).ok())
        .flatten();
    relay_log::mostrar_todos(base.as_ref(), inbox)
        .unwrap_or_default()
        .into_iter()
        .filter(|(id, _)| !id.is_empty())
        .collect()
}

/// Ticket of a receipt: `datos.ticket`, or the id prefix before `--`.
pub fn ticket_de_datos(id: &str, datos: &serde_json::Value) -> Option<String> {
    if let Some(t) = datos.get("ticket").and_then(|v| v.as_str()) {
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    filas::ticket_de_pedido(id)
}

/// `(ruta, ticket, celdas, derivado, motivo)` of every stale row.
///
/// Sticky `deferred`/`dropped`/`returned` rows never appear here; neither do
/// rows already showing the derived state. Only the header-carrying tables
/// count: like Python, rows before the header column check are skipped by
/// the caller matching `Ticket`/`State` header names.
pub fn diferencias(
    tablero: &Tablero,
    partes: &dyn Fn(&str) -> usize,
) -> Vec<(PathBuf, String, Vec<String>, String, String)> {
    let mut diff = Vec::new();
    let mut ruta_actual: Option<&Path> = None;
    let mut columna_estado = false;
    for (ruta, _, celdas) in &tablero.filas {
        if ruta_actual.is_none_or(|r| r != ruta) {
            ruta_actual = Some(ruta);
            columna_estado = false;
        }
        if celdas
            .first()
            .is_some_and(|c| c.trim().to_lowercase() == "ticket")
        {
            columna_estado = celdas
                .iter()
                .any(|c| c.trim() == "State" || c.trim() == "Estado");
            continue;
        }
        if !columna_estado || celdas.first().is_none_or(|c| c.is_empty()) {
            continue;
        }
        if celdas
            .iter()
            .all(|c| !c.is_empty() && c.chars().all(|c| c == '-'))
        {
            continue;
        }
        let ticket = celdas[0]
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_string();
        if ticket.is_empty() {
            continue;
        }
        // The comparison is against the rendered cell: a decision whose
        // sticky state the cell no longer shows is a diff to regenerate.
        let escrito = estado_de(celdas.get(3).map_or("", String::as_str));
        let (derivado, motivo) = derivar_ticket(
            tablero,
            &ticket,
            celdas.get(3).map_or("", String::as_str),
            partes,
        );
        if Some(derivado.as_str()) == escrito.as_deref() {
            continue;
        }
        diff.push((ruta.clone(), ticket, celdas.clone(), derivado, motivo));
    }
    diff
}

/// The written state that governs a ticket: its latest hand decision
/// when one exists, else the State cell of the (generated) board — the
/// legacy fallback until `sincronizar` seeds the cell decisions as
/// events.
#[must_use]
pub fn escrito_efectivo(tablero: &Tablero, ticket: &str, celda: &str) -> Option<String> {
    match tablero.decisiones.get(ticket) {
        Some(decision) => estado_de(&decision.estado),
        None => estado_de(celda),
    }
}

/// The State cell a decision renders as (`<estado> <fecha> (<nota>)`),
/// the same text shape `marcar` has always written, so the derivation
/// (sticky manual states, the `returned FECHA` mark) reads it exactly
/// like a written cell.
fn celda_de_decision(decision: &Decision) -> String {
    let fecha = decision.fecha.get(..10).unwrap_or("");
    let mut texto = format!("{} {}", decision.estado, fecha);
    let nota = decision.nota.trim();
    if !nota.is_empty() {
        texto.push_str(&format!(" ({nota})"));
    }
    texto.trim().to_string()
}

/// Derived `(estado, motivo)` of one ticket over the gathered board.
pub fn derivar_ticket(
    tablero: &Tablero,
    ticket: &str,
    celda: &str,
    partes: &dyn Fn(&str) -> usize,
) -> (String, String) {
    let celda_efectiva;
    let celda = match tablero.decisiones.get(ticket) {
        Some(decision) => {
            celda_efectiva = celda_de_decision(decision);
            &celda_efectiva
        }
        None => celda,
    };
    let mut entregas: Vec<Entrega> = tablero
        .recibos
        .values()
        .filter(|r| r.ticket == ticket)
        // A discarded or superseded attempt never decides the state; a
        // `closed` receipt is the integration itself and stays.
        .filter(|r| {
            let status = r.datos.get("status").and_then(|v| v.as_str()).unwrap_or("");
            !relay_log::consultas::es_final(status)
                || relay_log::consultas::normalizar(status) == "closed"
        })
        .map(|r| Entrega {
            id: r.id.clone(),
            datos: r.datos.clone(),
            en_main: r.en_main,
        })
        .collect();
    entregas.sort_by(|a, b| a.id.cmp(&b.id));
    let lanz: Vec<Lanzamiento> = tablero
        .lanzamientos
        .iter()
        .map(|e| Lanzamiento {
            id: e
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            ticket: e
                .get("ticket")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            ts: e
                .get("ts")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            vivo: e
                .get("id")
                .and_then(|v| v.as_str())
                .is_some_and(|id| tablero.vivos.contains(id)),
        })
        .collect();
    derivar(ticket, celda, &entregas, &lanz, partes(ticket), false)
}

/// `migrar` line: `epic/TICKET: escrito → derivado: motivo`.
pub fn linea_migrar(
    ruta: &Path,
    ticket: &str,
    celdas: &[String],
    derivado: &str,
    motivo: &str,
) -> String {
    let epica = ruta
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let escrito =
        estado_de(celdas.get(3).map_or("", String::as_str)).unwrap_or_else(|| "?".to_string());
    format!("{epica}/{ticket}: {escrito} → {derivado}: {motivo}")
}
