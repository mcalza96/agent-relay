//! EVENTOS-T1e: an `[encargo]` to a PM is an open obligation until answered.
//!
//! The mailbox ack only says a message was read; it never closes an
//! `[encargo]` (owner 2026-12-08). A row opens when `relay inbox send`
//! delivers an `[encargo]` to a PM mailbox and closes only on a recorded fact:
//! a message from that PM with `--re M-NNN`, or (T1f) an event on the object
//! the sender declared with `--objeto pr:N|ticket:ID`, read from `eventos`
//! after the watermark taken when it opened. `relay avisos pasar` closes the
//! fulfilled rows and reminds and escalates the rest
//! (`relay_avisos::encargos`). No message text is parsed beyond the label the
//! sender command already validates.

use rusqlite::{params, Connection, OptionalExtension};

use crate::Error;

/// One open `[encargo]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encargo {
    /// Mailbox that owes the answer (`PM-rust`).
    pub para: String,
    /// Message id in that mailbox (`M-1296`).
    pub id: String,
    /// Who sent it (`claude`).
    pub de: String,
    /// Opening instant, as the mailbox stamps it.
    pub abierta_ts: String,
    /// Declared object (`pr:1288`, `ticket:RUST-84B-FIRMAS`), if any.
    pub objeto: Option<String>,
    /// Last `eventos.id` when it opened: only later events fulfil it.
    pub desde: i64,
    /// For `pr:N`, the head registered when it opened.
    pub head: Option<String>,
}

/// Recibo statuses that end a PR or a ticket's request.
const FINALES: &[&str] = &["closed", "discarded", "descartado"];

/// `pr:<digits>` or `ticket:<ID>`; anything else is refused before writing.
pub fn objeto_valido(objeto: &str) -> bool {
    match objeto.split_once(':') {
        Some(("pr", n)) => !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()),
        Some(("ticket", id)) => {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        }
        _ => false,
    }
}

/// Add the T1f columns to a table created by T1e (idempotent).
pub(crate) fn migrar(base: &Connection) -> Result<(), Error> {
    let mut stmt = base.prepare("SELECT name FROM pragma_table_info('encargos')")?;
    let cols = stmt
        .query_map([], |f| f.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for (col, tipo) in [
        ("objeto", "TEXT"),
        ("desde", "INTEGER NOT NULL DEFAULT 0"),
        ("head", "TEXT"),
        ("origen", "TEXT"),
    ] {
        if !cols.iter().any(|c| c == col) {
            base.execute_batch(&format!("ALTER TABLE encargos ADD COLUMN {col} {tipo}"))?;
        }
    }
    Ok(())
}

/// Open the obligation for a delivered `[encargo]`; a resend is a no-op.
pub fn abrir(
    base: &Connection,
    para: &str,
    id: &str,
    de: &str,
    ts: &str,
    objeto: Option<&str>,
) -> Result<(), Error> {
    let desde: i64 =
        base.query_row("SELECT COALESCE(MAX(id), 0) FROM eventos", [], |f| f.get(0))?;
    let head = match objeto.and_then(|o| o.strip_prefix("pr:")) {
        Some(n) => base
            .query_row(
                "SELECT json_extract(datos, '$.pr_head') FROM eventos
                 WHERE tipo = 'recibo.escrito'
                   AND CAST(json_extract(datos, '$.pr') AS TEXT) = ?1
                   AND json_extract(datos, '$.pr_head') IS NOT NULL
                 ORDER BY id DESC LIMIT 1",
                params![n],
                |f| f.get::<_, String>(0),
            )
            .optional()?,
        None => None,
    };
    base.execute(
        "INSERT OR IGNORE INTO encargos(para, id, de, abierta_ts, objeto, desde, head)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![para, id, de, ts, objeto, desde, head],
    )?;
    Ok(())
}

/// Whether `id` is an open `[encargo]` owed by `quien`.
pub fn abierto(base: &Connection, quien: &str, id: &str) -> Result<bool, Error> {
    Ok(obtener(base, quien, id)?.is_some())
}

/// The open `[encargo]` `id` owed by `quien`, if any.
pub fn obtener(base: &Connection, quien: &str, id: &str) -> Result<Option<Encargo>, Error> {
    base.query_row(
        "SELECT para, id, de, abierta_ts, objeto, desde, head FROM encargos
          WHERE para = ?1 AND id = ?2 AND cerrada_ts IS NULL",
        params![quien, id],
        |f| {
            Ok(Encargo {
                para: f.get(0)?,
                id: f.get(1)?,
                de: f.get(2)?,
                abierta_ts: f.get(3)?,
                objeto: f.get(4)?,
                desde: f.get(5)?,
                head: f.get(6)?,
            })
        },
    )
    .optional()
    .map_err(Error::from)
}

/// Close `id` owed by `quien` with the answer `cierre` (e.g. `respuesta M-2720
/// en claude`). Returns false when nothing open matched.
pub fn cerrar(
    base: &Connection,
    quien: &str,
    id: &str,
    cierre: &str,
    ts: &str,
) -> Result<bool, Error> {
    let n = base.execute(
        "UPDATE encargos SET cerrada_ts = ?3, cierre = ?4
         WHERE para = ?1 AND id = ?2 AND cerrada_ts IS NULL",
        params![quien, id, ts, cierre],
    )?;
    Ok(n > 0)
}

/// Withdraw what the sender opened by mistake: close every open `[encargo]`
/// with `id` sent by `de` (NO-ACK-NEEDED). Returns false when nothing open
/// matched: someone else's row is never touched.
pub fn retirar(
    base: &Connection,
    de: &str,
    id: &str,
    motivo: &str,
    ts: &str,
) -> Result<bool, Error> {
    let cierre = format!("retirado: {motivo}");
    let n = base.execute(
        "UPDATE encargos SET cerrada_ts = ?4, cierre = ?3
          WHERE de = ?1 AND id = ?2 AND cerrada_ts IS NULL",
        params![de, id, cierre, ts],
    )?;
    Ok(n > 0)
}

/// Ids of the messages delivered to `buzon` that closed an obligation of
/// its owner (`cierre` = `respuesta <id> en <buzon>`): they are recorded, not
/// woken on.
pub fn respuestas_que_cierran(base: &Connection, buzon: &str) -> Result<Vec<String>, Error> {
    let sufijo = format!(" en {buzon}");
    let mut st =
        base.prepare("SELECT cierre FROM encargos WHERE cierre LIKE 'respuesta % en %'")?;
    let filas = st.query_map([], |f| f.get::<_, String>(0))?;
    let mut ids = Vec::new();
    for cierre in filas {
        let cierre = cierre?;
        if let Some(id) = cierre
            .strip_prefix("respuesta ")
            .and_then(|r| r.strip_suffix(sufijo.as_str()))
        {
            ids.push(id.to_string());
        }
    }
    Ok(ids)
}

/// Every open `[encargo]`, oldest first.
pub fn abiertos(base: &Connection) -> Result<Vec<Encargo>, Error> {
    let mut stmt = base.prepare(
        "SELECT para, id, de, abierta_ts, objeto, desde, head FROM encargos
         WHERE cerrada_ts IS NULL ORDER BY abierta_ts, para, id",
    )?;
    let filas = stmt.query_map([], |f| {
        Ok(Encargo {
            para: f.get(0)?,
            id: f.get(1)?,
            de: f.get(2)?,
            abierta_ts: f.get(3)?,
            objeto: f.get(4)?,
            desde: f.get(5)?,
            head: f.get(6)?,
        })
    })?;
    Ok(filas.collect::<Result<Vec<_>, _>>()?)
}

/// The recorded fact that fulfils `e`'s object after its watermark, as the
/// closing note; `None` while nothing happened (or no object was declared).
///
/// - `pr:N`: a recibo of PR N registers a head other than the one at opening,
///   or ends (`closed`, `discarded`).
/// - `ticket:ID`: a request of ticket ID first appears (launched), becomes
///   `delivered` (S1: the dev's work was handed in), or ends.
pub fn cumplido(base: &Connection, e: &Encargo) -> Result<Option<String>, Error> {
    let Some((clase, valor)) = e.objeto.as_deref().and_then(|o| o.split_once(':')) else {
        return Ok(None);
    };
    let filas = match clase {
        "pr" => recibos(
            base,
            "CAST(json_extract(datos, '$.pr') AS TEXT) = ?2",
            e.desde,
            valor,
        )?,
        "ticket" => recibos(
            base,
            "substr(pedido, 1, length(?2) + 2) = ?2 || '--'",
            e.desde,
            valor,
        )?,
        _ => return Ok(None),
    };
    for (pedido, status, head, previo) in filas {
        if FINALES.contains(&crate::consultas::normalizar(status.as_str())) {
            return Ok(Some(format!("{clase} {valor} {status} ({pedido})")));
        }
        match clase {
            "pr" if status == "delivered" && head.is_some() && head != e.head => {
                let corto: String = head.unwrap_or_default().chars().take(12).collect();
                return Ok(Some(format!("pr {valor} registrada en {corto}")));
            }
            "ticket" if previo.is_none() => {
                return Ok(Some(format!("ticket {valor} lanzado ({pedido})")));
            }
            "ticket" if status == "delivered" && previo.as_deref() != Some("delivered") => {
                return Ok(Some(format!("ticket {valor} entregado ({pedido})")));
            }
            _ => {}
        }
    }
    Ok(None)
}

/// One recibo event: request, status, `pr_head`, previous status.
type Fila = (String, String, Option<String>, Option<String>);

/// Recibo events after `desde` matching `filtro`: (request, status, pr_head,
/// the request's last status at or before `desde`, `None` if it had none).
fn recibos(base: &Connection, filtro: &str, desde: i64, valor: &str) -> Result<Vec<Fila>, Error> {
    let sql = format!(
        "SELECT pedido, COALESCE(json_extract(datos, '$.status'), ''),
                json_extract(datos, '$.pr_head'),
                (SELECT COALESCE(json_extract(a.datos, '$.status'), '') FROM eventos a
                 WHERE a.pedido = eventos.pedido AND a.id <= ?1 AND a.tipo = 'recibo.escrito'
                 ORDER BY a.id DESC LIMIT 1)
         FROM eventos WHERE id > ?1 AND tipo = 'recibo.escrito' AND {filtro}
         ORDER BY id"
    );
    let mut stmt = base.prepare(&sql)?;
    let filas = stmt.query_map(params![desde, valor], |f| {
        Ok((f.get(0)?, f.get(1)?, f.get(2)?, f.get(3)?))
    })?;
    Ok(filas.collect::<Result<Vec<_>, _>>()?)
}
