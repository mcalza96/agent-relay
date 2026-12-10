//! One board evaluation: rows, receipts, launches, verdicts.
//!
//! The CLI gathers the files (STATUS rows, `.delivery` receipts, the launch
//! log, the gate queue) and the git verdicts (`en_main`, `Cierra:` trailers);
//! this module joins them and runs [`crate::derivar::derivar`] once per
//! ticket. No `std::env`, no clock, no git here: everything arrives as data.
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

/// Everything `migrar`/`sincronizar`/`filas_derivadas` need, gathered once.
pub struct Tablero {
    /// `(ruta, índice, celdas)` over live `STATUS.md`.
    pub filas: Vec<(PathBuf, usize, Vec<String>)>,
    /// Receipts by request id.
    pub recibos: BTreeMap<String, Recibo>,
    /// Launch-log entries (raw).
    pub lanzamientos: Vec<serde_json::Value>,
    /// Ids of live launches (`records.vivo`, outside).
    pub vivos: BTreeSet<String>,
    /// Tickets named by a `Cierra:` trailer in `origin/main`.
    pub trailers: BTreeSet<String>,
}

/// Read the launch log (`inbox/.lanzar/log`): one JSON object per line.
pub fn leer_lanzamientos(inbox: &Path) -> Vec<serde_json::Value> {
    let Ok(texto) = std::fs::read_to_string(inbox.join(".lanzar").join("log")) else {
        return Vec::new();
    };
    texto
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// Read every live `.delivery` receipt (plus archived ones, like `_rutas_recibos`).
///
/// Single source (FUENTE-UNICA-R1): the id set unions the file walk with the
/// `recibos` table, and every payload comes from `mostrar_recibos` in one
/// pass (live file first, then archived, then the table row). Table-only
/// rows join with their stored payload; unreadable files stay out, as before.
pub fn leer_recibos(inbox: &Path) -> BTreeMap<String, serde_json::Value> {
    use std::collections::BTreeSet;
    let rutas = rutas_delivery(inbox);
    let mut ids: BTreeSet<String> = BTreeSet::new();
    let mut por_archivo: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    for ruta in &rutas {
        let Ok(texto) = std::fs::read_to_string(ruta) else {
            continue;
        };
        let Ok(datos) = serde_json::from_str::<serde_json::Value>(&texto) else {
            continue;
        };
        let id = datos.get("id").and_then(|v| v.as_str()).map_or_else(
            || {
                ruta.file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            },
            str::to_string,
        );
        if !id.is_empty() {
            ids.insert(id.clone());
            // Invalid ids never reach the table batch; keep the file payload.
            por_archivo.entry(id).or_insert(datos);
        }
    }
    // Table-only rows (projected, file pruned): the walk never sees them.
    // Read-only: never creates a missing database.
    let ruta_db = relay_log::ruta_db(inbox);
    let base = ruta_db
        .is_file()
        .then(|| relay_log::conectar(&ruta_db).ok())
        .flatten();
    if let Some(ref base) = base {
        if let Ok(mut consulta) = base.prepare("SELECT id FROM recibos") {
            if let Ok(filas) = consulta.query_map([], |fila| fila.get::<_, String>(0)) {
                for fila in filas.flatten() {
                    ids.insert(fila);
                }
            }
        }
    }
    let validos: Vec<relay_core::ids::PedidoId> = ids
        .iter()
        .filter_map(|id| relay_core::ids::PedidoId::nuevo(id).ok())
        .collect();
    let lote = base
        .as_ref()
        .map_or_else(
            || relay_log::mostrar_recibos(None, inbox, &validos),
            |base| relay_log::mostrar_recibos(Some(base), inbox, &validos),
        )
        .unwrap_or_default();
    let mut out = BTreeMap::new();
    for id in ids {
        if let Some(datos) = lote
            .get(&id)
            .and_then(|v| v.clone())
            .or_else(|| por_archivo.remove(&id))
        {
            out.insert(id, datos);
        }
    }
    out
}

/// Live `.lanzar/*.delivery` plus `archivo/**`, sorted.
fn rutas_delivery(inbox: &Path) -> Vec<PathBuf> {
    let lanzar = inbox.join(".lanzar");
    let mut rutas: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&lanzar) {
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "delivery") {
                rutas.push(p);
            }
        }
    }
    let archivo = lanzar.join("archivo");
    if archivo.is_dir() {
        let mut pila = vec![archivo];
        while let Some(dir) = pila.pop() {
            if let Ok(rd) = std::fs::read_dir(&dir) {
                for e in rd.filter_map(|e| e.ok()) {
                    let p = e.path();
                    if p.is_dir() {
                        pila.push(p);
                    } else if p.extension().is_some_and(|x| x == "delivery") {
                        rutas.push(p);
                    }
                }
            }
        }
    }
    rutas.sort();
    rutas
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

/// Derived `(estado, motivo)` of one ticket over the gathered board.
pub fn derivar_ticket(
    tablero: &Tablero,
    ticket: &str,
    celda: &str,
    partes: &dyn Fn(&str) -> usize,
) -> (String, String) {
    let mut entregas: Vec<Entrega> = tablero
        .recibos
        .values()
        .filter(|r| r.ticket == ticket)
        .filter(|r| {
            !matches!(
                r.datos.get("status").and_then(|v| v.as_str()).unwrap_or(""),
                "descartado" | "superseded" | "dropped"
            )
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
    let trailer = tablero.trailers.contains(ticket);
    derivar(
        ticket,
        celda,
        &entregas,
        &lanz,
        partes(ticket),
        trailer,
        false,
    )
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
