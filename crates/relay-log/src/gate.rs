//! Gate results as events (FUENTE-UNICA-S5): one `gate.finished` fact per
//! finished run, stored in the `eventos` table of `eventos.db`.
//!
//! The fact carries the whole gate row as written before the cut (same JSON
//! keys the readers always consumed), keyed by the gated tree in the
//! `pedido` column. Like the `aviso` and `mandato` facts, it never passes
//! through the request state machine and never touches a projection:
//! `registrar` never sees it. This module is the only writer; readers go
//! through [`crate::consultas::gate_rows`].

use std::path::Path;

use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::Value;

use crate::Error;

/// Event type of one finished gate run.
pub const TIPO: &str = "gate.finished";

/// Actor recorded on every gate fact.
pub const ACTOR: &str = "gate";

/// Fallback timestamp when a row carries no `inicio`.
const EPOCA: &str = "1970-01-01T00:00:00Z";

/// `pedido` key of a gate row: its tree, else its sha, else its ticket.
#[must_use]
pub fn key_for(row: &Value) -> String {
    for campo in ["tree", "sha", "ticket"] {
        if let Some(texto) = row
            .get(campo)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            return format!("gate:{texto}");
        }
    }
    "gate:unknown".to_string()
}

/// Records one gate row as a `gate.finished` event and returns its event id.
///
/// The row must be a JSON object; anything else is rejected without writing
/// (a gate result is never guessed). The timestamp is the row's `inicio`
/// when present, so `gate_rows_since` applies the retention criterion over
/// the run start, exactly like the old live-book window did.
pub fn registrar(base: &mut Connection, row: &Value) -> Result<i64, Error> {
    if !row.is_object() {
        return Err(Error::Json {
            motivo: "gate row is not a JSON object".to_string(),
        });
    }
    let ts = row
        .get("inicio")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(EPOCA)
        .to_string();
    let compact = compactar(row);
    let tx = base.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let id = crate::consultas::next_event_id(&tx)?;
    tx.execute(
        "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
         VALUES(?1, NULL, ?2, ?3, ?4, ?5, ?6)",
        params![
            key_for(row),
            TIPO,
            compact.to_string(),
            ACTOR,
            ts,
            format!("{TIPO}:{id}"),
        ],
    )?;
    tx.commit()?;
    Ok(id)
}

/// Opens the event database of `root` (a gestion or an inbox root) only
/// when the file already exists; readers never create it.
#[must_use]
pub fn connection_for(root: &Path) -> Option<Connection> {
    let inbox = relay_core::inbox::resolve_inbox(root);
    crate::connect_if_present(&crate::ruta_db(&inbox))
}

/// Every gate row recorded under `root`, oldest first; an absent database
/// reads as an empty book (the missing-file behavior of the old book).
#[must_use]
pub fn rows_for(root: &Path) -> Vec<Value> {
    let Some(base) = connection_for(root) else {
        return Vec::new();
    };
    crate::consultas::gate_rows(&base).unwrap_or_default()
}

/// Every gate row under `root`, oldest first, without the bulky
/// `pruebas`/`avisos`/`comando` keys (each `pruebas` runs to hundreds of
/// KB): for readers that only decide on the verdict fields. An absent
/// database reads as an empty book.
#[must_use]
pub fn rows_resumen_for(root: &Path) -> Vec<Value> {
    let Some(base) = connection_for(root) else {
        return Vec::new();
    };
    crate::consultas::gate_rows_resumen(&base, None, None).unwrap_or_default()
}

/// Summary gate rows under `root` after event id `tras` and at or after
/// `desde` (ISO UTC text), oldest first, with their ids (see
/// [`crate::consultas::gate_rows_resumen_tras`]); an absent database
/// reads as an empty book.
#[must_use]
pub fn rows_resumen_tras(root: &Path, desde: &str, tras: i64) -> Vec<(i64, Value)> {
    let Some(base) = connection_for(root) else {
        return Vec::new();
    };
    crate::consultas::gate_rows_resumen_tras(&base, desde, tras).unwrap_or_default()
}

/// Gate rows of one mode under `root`, oldest first; an absent database
/// reads as an empty book. `modo` is decided by the generated column.
#[must_use]
pub fn rows_for_modo(root: &Path, modo: &str) -> Vec<Value> {
    let Some(base) = connection_for(root) else {
        return Vec::new();
    };
    crate::consultas::gate_rows_modo(&base, modo).unwrap_or_default()
}

/// Records one gate row in the database of `root` (creating it through the
/// single schema owner when absent): the delivery writer's only door.
pub fn record_at(root: &Path, row: &Value) -> Result<i64, Error> {
    let inbox = relay_core::inbox::resolve_inbox(root);
    let mut base = crate::conectar(&crate::ruta_db(&inbox))?;
    registrar(&mut base, row)
}

/// Most failed-test names a `gate.finished` event keeps.
const FALLOS_MAX: usize = 50;

/// Sidecar next to the gate log holding the per-test detail (`pruebas`).
fn sidecar_of(log: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(format!("{log}.pruebas.json"))
}

/// Most cases the event keeps of the per-test detail.
const TOP_MAX: usize = 30;

/// Reduced per-test detail kept in the event when the log's sidecar is not
/// there: every failed/flaky case plus the slowest ones, as
/// `{id, seconds, status, flaky}`, at most [`TOP_MAX`].
fn reduce_cases(cases: &[Value]) -> Vec<Value> {
    let secs = |c: &Value| c.get("seconds").and_then(Value::as_f64).unwrap_or(0.0);
    let bad = |c: &Value| {
        matches!(
            c.get("status").and_then(Value::as_str),
            Some("failed" | "error")
        ) || c.get("flaky").and_then(Value::as_bool).unwrap_or(false)
    };
    let mut ranked: Vec<&Value> = cases.iter().filter(|c| c.get("id").is_some()).collect();
    ranked.sort_by(|a, b| {
        bad(b).cmp(&bad(a)).then(
            secs(b)
                .partial_cmp(&secs(a))
                .unwrap_or(std::cmp::Ordering::Equal),
        )
    });
    ranked
        .into_iter()
        .take(TOP_MAX)
        .map(|c| {
            serde_json::json!({
                "id": c["id"],
                "seconds": secs(c),
                "status": c.get("status").cloned().unwrap_or(Value::Null),
                "flaky": c.get("flaky").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect()
}

fn cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// The slim form of a gate row stored in `eventos.datos`: verdict, failed
/// test names (at most [`FALLOS_MAX`]) and the log path. The per-test detail
/// (`pruebas`) moves to a sidecar file beside the log; the event never
/// exceeds [`crate::acotar::TOPE_EVENTO`].
#[must_use]
pub fn compactar(row: &Value) -> Value {
    let mut slim = row.clone();
    let Some(map) = slim.as_object_mut() else {
        return slim;
    };
    let pruebas = map.remove("pruebas");
    if let Some(Value::Array(cases)) = &pruebas {
        let failed: Vec<Value> = cases
            .iter()
            .filter(|c| {
                matches!(
                    c.get("status").and_then(Value::as_str),
                    Some("failed" | "error")
                ) || c.get("flaky").and_then(Value::as_bool).unwrap_or(false)
            })
            .filter_map(|c| c.get("id").cloned())
            .collect();
        // `fallos` already names the failures (display form) when the row
        // carries it; the ids are only a fallback, never a second spelling.
        let has_fallos = map
            .get("fallos")
            .and_then(Value::as_array)
            .is_some_and(|f| !f.is_empty());
        if !has_fallos && !failed.is_empty() {
            map.insert("fallos".into(), Value::Array(failed));
        }
        let reduced = reduce_cases(cases);
        if !reduced.is_empty() {
            map.insert("pruebas_top".into(), Value::Array(reduced));
        }
        let log = map.get("log").and_then(Value::as_str).unwrap_or("");
        if !log.is_empty() && std::path::Path::new(log).parent().is_some_and(Path::is_dir) {
            let _ = std::fs::write(sidecar_of(log), Value::Array(cases.clone()).to_string());
        }
    }
    if let Some(Value::Array(f)) = map.get_mut("fallos") {
        f.truncate(FALLOS_MAX);
    }
    if let Some(Value::String(c)) = map.get_mut("comando") {
        *c = cut(c, 500);
    }
    if let Some(Value::Array(a)) = map.get_mut("avisos") {
        a.truncate(20);
        for item in a.iter_mut() {
            if let Value::String(s) = item {
                *s = cut(s, 200);
            }
        }
    }
    crate::acotar::acotar(&mut slim);
    slim
}

/// Per-test cases of a gate row: inline `pruebas` for legacy rows, else the
/// sidecar written beside its `log`, else the reduced `pruebas_top`; empty when neither exists (callers then
/// fall back to `fallos`).
#[must_use]
pub fn pruebas_de(row: &Value) -> Vec<Value> {
    if let Some(Value::Array(cases)) = row.get("pruebas") {
        return cases.clone();
    }
    let from_sidecar = row
        .get("log")
        .and_then(Value::as_str)
        .filter(|l| !l.is_empty())
        .and_then(|log| std::fs::read_to_string(sidecar_of(log)).ok())
        .and_then(|t| serde_json::from_str::<Vec<Value>>(&t).ok());
    from_sidecar.unwrap_or_else(|| match row.get("pruebas_top") {
        Some(Value::Array(top)) => top.clone(),
        _ => Vec::new(),
    })
}
