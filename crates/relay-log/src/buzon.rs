//! Mailbox messages as events.
//!
//! Sends, acks and text annotations are facts in the
//! `eventos` table, keyed by mailbox in the `pedido` column. Like the
//! `aviso`, `mandato` and `gate` facts, they never pass through the
//! request state machine and never touch a projection: `registrar`
//! never sees them. This module is the only writer; readers go through
//! the fold doors below.
//!
//! Event types (all under `pedido = "buzon:<mailbox>"`):
//! - `mensaje.enviado`: one row, with sender, cell text and stamp. `vez`
//!   disambiguates legacy duplicate ids (a pre-cut file may hold two `M-1`
//!   rows, which `check` flags); live sends always use `vez = 0`.
//! - `mensaje.ack`: the read stamp and actor, keyed by the row generation
//!   (`id` + `sent` stamp): an ack of an old generation never swallows the
//!   ack of a newer live row with the same id. Re-acking a read row is a
//!   no-op. Ack facts recorded before the generation key carry no `sent`
//!   and still apply by id (first one wins, like before).
//! - `mensaje.anotado`: a full replacement cell text (the `reemplazar` note
//!   and the grouped-fact suffix); the last one wins.
//! - `mensaje.archivado`: legacy, never written any more. Old rows still
//!   fold as a read mark. Retention (`crate::retiro`) deletes old read
//!   messages without writing any event.
//!
//! The `datos` JSON never carries `ticket`/`pr` keys, so the generated
//! `ticket`/`pr` columns stay out of the way (`v_pr` needs a non-null `pr`,
//! and a `ticket` of `buzon:<name>` never matches a real ticket query).

use std::collections::HashMap;

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::Value;

use crate::Error;

/// Event type of a sent message.
pub const SENT: &str = "mensaje.enviado";
/// Event type of a read acknowledgement.
pub const ACK: &str = "mensaje.ack";
/// Event type of a cell-text replacement.
pub const NOTED: &str = "mensaje.anotado";
/// Legacy event type of an archive move (read-only: folds as a read mark).
const ARCHIVED: &str = "mensaje.archivado";

/// `pedido` key scoping every fact of a mailbox.
#[must_use]
pub fn key(mailbox: &str) -> String {
    format!("buzon:{mailbox}")
}

/// A read stamp: when the row was acked and by whom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadMark {
    /// Read cell (`bridge_now` stamp).
    pub when: String,
    /// Ack actor (empty for legacy rows without a stamp).
    pub by: String,
}

/// One mailbox row folded from its events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// `M-NNN` id.
    pub id: String,
    /// Mailbox holding it.
    pub mailbox: String,
    /// Sender of the `enviado` fact.
    pub sender: String,
    /// Cell text: last `anotado`, else the `enviado` text.
    pub text: String,
    /// Sent stamp of the `enviado` fact.
    pub sent: String,
    /// First `ack`, if any.
    pub read: Option<ReadMark>,
}

fn field(data: &Value, name: &str) -> Result<String, Error> {
    data.get(name)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| Error::Json {
            motivo: format!("message fact without {name}"),
        })
}

/// Numeric part of an `M-NNN` id, for ordering.
fn number(id: &str) -> Option<i64> {
    id.strip_prefix("M-")?.parse::<i64>().ok()
}

fn insert(
    base: &Connection,
    mailbox: &str,
    kind: &str,
    data: &Value,
    actor: &str,
    ts: &str,
    origin: &str,
) -> Result<bool, Error> {
    let n = base.execute(
        "INSERT OR IGNORE INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
         VALUES(?1, NULL, ?2, ?3, ?4, ?5, ?6)",
        params![key(mailbox), kind, data.to_string(), actor, ts, origin],
    )?;
    Ok(n > 0)
}

/// Records a sent message; false when this `(mailbox, id, vez)` was recorded.
/// Live sends use `vez = 0`; the legacy importer counts one `vez` per
/// same-id row so pre-cut duplicates survive as two rows.
pub fn record_sent(
    base: &Connection,
    mailbox: &str,
    id: &str,
    sender: &str,
    text: &str,
    sent: &str,
    vez: u32,
) -> Result<bool, Error> {
    let data = serde_json::json!({
        "buzon": mailbox,
        "id": id,
        "sender": sender,
        "text": text,
        "sent": sent,
    });
    insert(
        base,
        mailbox,
        SENT,
        &data,
        sender,
        sent,
        &format!("{SENT}:{mailbox}:{id}:{vez}"),
    )
}

/// Records an ack of the generation sent at `sent`; false when that
/// generation was already acked (one ack per generation wins). The `sent`
/// stamp tells generations apart: two rows may share an `id` (a pre-cut
/// file reissued ids after archiving moved rows out of the live view), and
/// the old generation's ack must not swallow the live row's.
pub fn record_ack(
    base: &Connection,
    mailbox: &str,
    id: &str,
    sent: &str,
    when: &str,
    by: &str,
) -> Result<bool, Error> {
    let data = serde_json::json!({
        "buzon": mailbox,
        "id": id,
        "sent": sent,
        "when": when,
        "actor": by,
    });
    insert(
        base,
        mailbox,
        ACK,
        &data,
        by,
        when,
        &format!("{ACK}:{mailbox}:{id}:{sent}"),
    )
}

/// Last signal epoch of `mailbox`: the newest read acknowledgement of
/// that mailbox, or the newest message it sent (sender in `actor`, as
/// [`record_sent`] writes it), whichever is later. Session activity
/// reports are not a signal: a live session that never reads its mail
/// has none. Neither is an ack the system wrote: the motor's own, or
/// the one stamped together with a system note (a replaced or resolved
/// notice), which carries no actor. `None` when the mailbox never acked
/// nor sent.
pub fn ultima_senal(base: &Connection, mailbox: &str) -> Result<Option<i64>, Error> {
    let mut mejor: Option<i64> = None;
    let mut recoge = |ts: String| {
        if let Some(epoca) = relay_core::epoch_of(&ts) {
            mejor = Some(mejor.map_or(epoca, |m: i64| m.max(epoca)));
        }
    };
    let par = |fila: &rusqlite::Row<'_>| {
        Ok((
            fila.get::<_, Option<String>>(0)?.unwrap_or_default(),
            fila.get::<_, String>(1)?,
        ))
    };
    let mut anotados: std::collections::HashSet<(String, String)> =
        std::collections::HashSet::new();
    {
        let mut consulta = base.prepare(
            "SELECT json_extract(datos, '$.id'), ts FROM eventos
             WHERE pedido = ?1 AND tipo = ?2 AND actor = 'sistema'",
        )?;
        for fila in consulta.query_map(params![key(mailbox), NOTED], par)? {
            anotados.insert(fila?);
        }
    }
    {
        let mut consulta = base.prepare(
            "SELECT json_extract(datos, '$.id'), ts FROM eventos
             WHERE pedido = ?1 AND tipo = ?2 AND COALESCE(actor, '') <> 'motor'",
        )?;
        for fila in consulta.query_map(params![key(mailbox), ACK], par)? {
            let ack = fila?;
            if !anotados.contains(&ack) {
                recoge(ack.1);
            }
        }
    }
    {
        let mut consulta = base.prepare("SELECT ts FROM eventos WHERE tipo = ?1 AND actor = ?2")?;
        let filas = consulta.query_map(params![SENT, mailbox], |fila| fila.get::<_, String>(0))?;
        for fila in filas {
            recoge(fila?);
        }
    }
    Ok(mejor)
}

/// Records a replacement cell text; false when this exact text was recorded.
/// Callers only annotate unread rows (like the old file rewrite); the fold
/// applies every annotation in arrival order, so the last one wins.
pub fn record_noted(
    base: &Connection,
    mailbox: &str,
    id: &str,
    text: &str,
    by: &str,
    ts: &str,
) -> Result<bool, Error> {
    let data = serde_json::json!({
        "buzon": mailbox,
        "id": id,
        "text": text,
    });
    insert(
        base,
        mailbox,
        NOTED,
        &data,
        by,
        ts,
        &format!("{NOTED}:{mailbox}:{id}:{:x}", text_hash(text)),
    )
}

/// 64-bit FNV-1a over the text: only disambiguates `origen`, never a secret.
fn text_hash(text: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Whether `mailbox` already holds any `mensaje.*` fact (the legacy-import
/// guard: once seeded, the files are never parsed again).
pub fn seeded(base: &Connection, mailbox: &str) -> Result<bool, Error> {
    let found: Option<i64> = base
        .query_row(
            "SELECT 1 FROM eventos WHERE pedido = ?1 AND tipo LIKE 'mensaje.%' LIMIT 1",
            [key(mailbox)],
            |row| row.get(0),
        )
        .ok();
    Ok(found.is_some())
}

struct Fact {
    kind: String,
    data: Value,
}

fn facts(base: &Connection, mailbox: &str) -> Result<Vec<Fact>, Error> {
    let rows = crate::consultas::json_rows(
        base,
        "SELECT tipo, datos FROM eventos WHERE pedido = ?1 ORDER BY id",
        [key(mailbox)],
    )?;
    Ok(rows
        .into_iter()
        .map(|(kind, data)| Fact { kind, data })
        .collect())
}

/// Folds every fact of `mailbox` into rows, in numeric id order (arrival
/// order within an id, so a legacy duplicate keeps both rows like the file).
/// One pass: each id maps to its row positions, so a mailbox with thousands
/// of acks folds in linear time instead of rescanning every row per fact.
fn fold(base: &Connection, mailbox: &str) -> Result<Vec<Row>, Error> {
    let mut rows: Vec<Row> = Vec::new();
    let mut by_id: HashMap<String, Vec<usize>> = HashMap::new();
    for fact in facts(base, mailbox)? {
        match fact.kind.as_str() {
            SENT => {
                let id = field(&fact.data, "id")?;
                by_id.entry(id.clone()).or_default().push(rows.len());
                rows.push(Row {
                    id,
                    mailbox: mailbox.to_string(),
                    sender: field(&fact.data, "sender")?,
                    text: field(&fact.data, "text")?,
                    sent: field(&fact.data, "sent")?,
                    read: None,
                });
            }
            ACK => {
                let id = field(&fact.data, "id")?;
                let when = field(&fact.data, "when")?;
                let by = field(&fact.data, "actor")?;
                let sent = fact
                    .data
                    .get("sent")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                for &i in by_id.get(&id).map_or(&[][..], Vec::as_slice) {
                    if rows[i].read.is_some() {
                        continue;
                    }
                    if let Some(ref s) = sent {
                        if rows[i].sent != *s {
                            continue;
                        }
                    }
                    rows[i].read = Some(ReadMark {
                        when: when.clone(),
                        by: by.clone(),
                    });
                }
            }
            NOTED => {
                let id = field(&fact.data, "id")?;
                let text = field(&fact.data, "text")?;
                for &i in by_id.get(&id).map_or(&[][..], Vec::as_slice) {
                    rows[i].text = text.clone();
                }
            }
            // Legacy fact: archiving is now just "read" (retention deletes
            // old read rows), so an old archive move marks the row read.
            ARCHIVED => {
                let id = field(&fact.data, "id")?;
                let month = field(&fact.data, "mes")?;
                let sent = fact
                    .data
                    .get("sent")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                for &i in by_id.get(&id).map_or(&[][..], Vec::as_slice) {
                    if rows[i].read.is_some() {
                        continue;
                    }
                    if let Some(ref s) = sent {
                        if rows[i].sent != *s {
                            continue;
                        }
                    }
                    rows[i].read = Some(ReadMark {
                        when: month.clone(),
                        by: "archivo".to_string(),
                    });
                }
            }
            _ => {}
        }
    }
    rows.sort_by_key(|r| number(&r.id));
    Ok(rows)
}

/// Rows of `mailbox`, in numeric id order.
pub fn live(base: &Connection, mailbox: &str) -> Result<Vec<Row>, Error> {
    fold(base, mailbox)
}

/// Every row of `mailbox` (same as [`live`]: retention deletes, nothing is
/// archived aside), in numeric id order.
pub fn all(base: &Connection, mailbox: &str) -> Result<Vec<Row>, Error> {
    fold(base, mailbox)
}

/// Mailboxes with at least one `mensaje.*` fact, ordered.
pub fn mailboxes(base: &Connection) -> Result<Vec<String>, Error> {
    let mut query = base.prepare(
        "SELECT DISTINCT pedido FROM eventos WHERE pedido LIKE 'buzon:%' ORDER BY pedido",
    )?;
    let rows = query.query_map([], |row| row.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        let pedido = row.map_err(Error::Sql)?;
        if let Some(name) = pedido.strip_prefix("buzon:") {
            out.push(name.to_string());
        }
    }
    Ok(out)
}

/// Highest numeric message id of `mailbox`, (0 when none).
/// Only the sent facts carry ids that create rows, so acks and notes are
/// never read here.
pub fn max_id(base: &Connection, mailbox: &str) -> Result<i64, Error> {
    let sent = crate::consultas::json_rows(
        base,
        "SELECT tipo, datos FROM eventos WHERE pedido = ?1 AND tipo = ?2",
        params![key(mailbox), SENT],
    )?;
    let mut max = 0_i64;
    for (_, data) in sent {
        if let Some(n) = number(&field(&data, "id")?) {
            max = max.max(n);
        }
    }
    Ok(max)
}

/// Takes the next message number of `mailbox` from its counter row. The
/// first send of a mailbox with history seeds the counter once from the
/// sent events and the recorded keys; every later send is one row update,
/// never a walk over the events.
fn siguiente_numero(base: &Connection, mailbox: &str) -> Result<i64, Error> {
    let updated = base.execute(
        "UPDATE buzon_contador SET ultimo = ultimo + 1 WHERE buzon = ?1",
        [mailbox],
    )?;
    if updated == 0 {
        let recorded: i64 = base
            .query_row(
                "SELECT COALESCE(MAX(CAST(substr(id, 3) AS INTEGER)), 0) FROM buzon_claves
                 WHERE buzon = ?1",
                [mailbox],
                |row| row.get(0),
            )
            .unwrap_or(0);
        let seed = max_id(base, mailbox)?.max(recorded) + 1;
        base.execute(
            "INSERT INTO buzon_contador(buzon, ultimo) VALUES(?1, ?2)
             ON CONFLICT(buzon) DO UPDATE SET ultimo = ultimo + 1",
            params![mailbox, seed],
        )?;
    }
    Ok(base.query_row(
        "SELECT ultimo FROM buzon_contador WHERE buzon = ?1",
        [mailbox],
        |row| row.get(0),
    )?)
}

/// The `M-NNN` id already recorded for a send `clave`, if any. Read-only:
/// unlike [`reservar`] it never takes a number, so retiring a notice can
/// find its row without reserving a new id.
pub fn clave_registrada(base: &Connection, clave: &str) -> Result<Option<String>, Error> {
    Ok(base
        .query_row(
            "SELECT id FROM buzon_claves WHERE clave = ?1",
            [clave],
            |row| row.get::<_, String>(0),
        )
        .optional()?)
}

/// Reserves the stable `M-NNN` id of one send (FUENTE-UNICA-S7: the single
/// outbox lives in `eventos.db`; the per-mailbox `<pm>.avisos.db` files are
/// retired). A known `clave` returns its recorded id with `false` (an
/// idempotent resend writes no new row); a new key takes one past every id
/// the mailbox ever held — message rows and recorded keys alike — with
/// `true`. The caller holds the mailbox file lock, so the read-compute-write
/// stays serial per mailbox like the old AUTOINCREMENT.
pub fn reservar(base: &Connection, mailbox: &str, clave: &str) -> Result<(String, bool), Error> {
    if let Some(id) = clave_registrada(base, clave)? {
        return Ok((id, false));
    }
    let n = siguiente_numero(base, mailbox)?;
    let id = format!("M-{n}");
    let inserted = base.execute(
        "INSERT OR IGNORE INTO buzon_claves(clave, buzon, id) VALUES(?1, ?2, ?3)",
        params![clave, mailbox, id],
    )?;
    if inserted == 0 {
        let id: String = base.query_row(
            "SELECT id FROM buzon_claves WHERE clave = ?1",
            [clave],
            |row| row.get(0),
        )?;
        return Ok((id, false));
    }
    Ok((id, true))
}

/// Every reserved send key that starts with `prefix`, as
/// `(clave, buzon, id)` in reservation order: the senders that key a fact
/// read back where its notices went from the one key store, instead of
/// keeping a side record (AVISOS-RESULTADO-A-EVENTO).
pub fn claves_con_prefijo(
    base: &Connection,
    prefix: &str,
) -> Result<Vec<(String, String, String)>, Error> {
    let mut stmt = base.prepare(
        "SELECT clave, buzon, id FROM buzon_claves
         WHERE substr(clave, 1, length(?1)) = ?1 ORDER BY rowid",
    )?;
    let rows = stmt.query_map([prefix], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Error::Sql)
}

/// Whether a send key containing `fragment` was already reserved: the
/// matching notice went out (the resend path returns `duplicated`), so the
/// caller can skip recomputing it. Read-only. `fragment` must not contain
/// LIKE wildcards; the low-disk key (`disco-bajo:<dia>`) never does.
pub fn clave_contiene(base: &Connection, fragment: &str) -> Result<bool, Error> {
    let n: i64 = base.query_row(
        "SELECT COUNT(*) FROM buzon_claves WHERE clave LIKE '%' || ?1 || '%'",
        [fragment],
        |row| row.get(0),
    )?;
    Ok(n > 0)
}

/// Path of the retired per-mailbox outbox of `mailbox`.
fn legacy_outbox_path(root: &std::path::Path, mailbox: &str) -> std::path::PathBuf {
    root.join(".relay").join(format!("{mailbox}.avisos.db"))
}

/// Moves the retired `<mailbox>.avisos.db` idempotence keys into
/// `buzon_claves` once (same key text, same `M-NNN` ids), then removes the
/// file. A missing or unreadable file imports nothing and never fails the
/// send it precedes.
pub fn importar_claves(
    base: &Connection,
    root: &std::path::Path,
    mailbox: &str,
) -> Result<usize, Error> {
    let path = legacy_outbox_path(root, mailbox);
    if !path.is_file() {
        return Ok(0);
    }
    // One line: the single-writer gate only sanctions a read-only open
    // when `SQLITE_OPEN_READ_ONLY` shares the `open_with_flags` line.
    let legacy = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY);
    let Ok(legacy) = legacy else {
        return Ok(0);
    };
    let Ok(mut stmt) = legacy.prepare("SELECT key, recipient, id FROM outbox") else {
        return Ok(0);
    };
    let Ok(rows) = stmt.query_map([], |row| {
        let clave: String = row.get(0)?;
        let buzon: String = row.get(1)?;
        let n: i64 = row.get(2)?;
        Ok((clave, buzon, format!("M-{n}")))
    }) else {
        return Ok(0);
    };
    let mut n = 0;
    for row in rows.flatten() {
        let (clave, buzon, id) = row;
        if base
            .execute(
                "INSERT OR IGNORE INTO buzon_claves(clave, buzon, id) VALUES(?1, ?2, ?3)",
                params![clave, buzon, id],
            )
            .is_ok()
        {
            n += 1;
        }
    }
    // Close the statement and the connection first: Windows refuses to
    // remove a file another handle still holds (Unix unlinks regardless).
    drop(stmt);
    drop(legacy);
    let _ = std::fs::remove_file(&path);
    Ok(n)
}
