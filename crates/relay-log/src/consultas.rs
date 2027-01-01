//! Queries over the `recibos` projection table: each reads at most
//! O(result) rows through an expression index (created by the DDL in
//! `esquema.rs`; tests pin it with `EXPLAIN QUERY PLAN`) instead of
//! re-reading every receipt file on each pass.
//!
//! The delivery queries look only at live `.delivery` rows and exclude
//! the final states. The importer also upserts archived `.delivery`
//! files (live files win, native projections win over imports), so an
//! archived-only receipt answers here; archived files never emit events.
#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::rc::Rc;

use relay_core::ids::{NumeroPr, Sha};
use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::Error;

/// Estados finales en grafía canónica: las grafías de recibo de los
/// estados terminales de `relay_core::estado::Estado::es_terminal`, el
/// único dueño del conjunto. Solo alimenta el SQL ([`finales_sql`], que
/// suma las grafías viejas vía [`estados_sql`]); el veredicto en código
/// es [`es_final`], construido sobre `es_terminal`.
pub const FINALES_CANONICOS: &[&str] = &["closed", "superseded", "discarded"];

/// Una grafía vieja a la canónica (`descartado` → `discarded`,
/// `bloqueado` → `blocked`, `cerrado` → `closed`, `dropped` → `discarded`).
/// Lo desconocido pasa intacto: normalizar nunca inventa un estado.
#[must_use]
pub fn normalizar(estado: &str) -> &str {
    ALIAS
        .iter()
        .find(|(viejo, _)| *viejo == estado)
        .map_or(estado, |(_, canonico)| canonico)
}

/// Grafías viejas y su forma canónica: la única tabla de alias.
const ALIAS: &[(&str, &str)] = &[
    ("descartado", "discarded"),
    ("bloqueado", "blocked"),
    ("cerrado", "closed"),
    ("dropped", "discarded"),
];

/// Orders event rows by the instant their `ts` names, normalizing the
/// legacy offsets at read time: the store keeps old `+00:00` and local
/// `-03:00` rows, and a textual compare mixes them three hours apart. The
/// stored text is never edited.
fn ordenar_por_ts(filas: &mut [Value]) {
    filas.sort_by_key(instante_de_ts);
}

/// Epoch of a row's `ts` (or its signature `fecha`), parsed with the one
/// time reader; `None` sorts first, like an unreadable stamp.
fn instante_de_ts(fila: &Value) -> Option<i64> {
    fila.get("ts")
        .or_else(|| fila.get("fecha"))
        .and_then(Value::as_str)
        .and_then(relay_core::tiempo::parsear_iso)
        .map(|e| e as i64)
}

/// Rewrites a row's stamp to canonical UTC (`Z`), old row or new: the read
/// migration that keeps every consumer on one format without editing the
/// store.
fn normalizar_ts(fila: &mut Value) {
    let campo = if fila.get("ts").is_some() {
        "ts"
    } else {
        "fecha"
    };
    let Some(texto) = fila.get(campo).and_then(Value::as_str) else {
        return;
    };
    if let Some(utc) = relay_core::tiempo::utc(texto) {
        fila[campo] = json!(utc);
    }
}

/// Toda grafía de `estados` (canónica o vieja), citada para SQL:
/// `'closed', 'cerrado', …`. Las consultas la derivan de aquí en vez
/// de repetir la lista.
pub(crate) fn estados_sql(estados: &[&str]) -> String {
    estados
        .iter()
        .flat_map(|e| {
            let canonico = normalizar(e);
            std::iter::once(canonico).chain(
                ALIAS
                    .iter()
                    .filter(move |(_, c)| *c == canonico)
                    .map(|(v, _)| *v),
            )
        })
        .map(|e| format!("'{e}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Grafías de todos los finales, para el SQL de los lectores.
pub(crate) fn finales_sql() -> String {
    estados_sql(FINALES_CANONICOS)
}

/// ¿Estado final? Traduce la grafía de recibo al estado del enum con el
/// traductor común y pregunta a `Estado::es_terminal`, el único dueño
/// del conjunto: `descartado`, `dropped` y `discarded` cuentan igual,
/// sin listas gemelas en cada lector. Lo desconocido no es final.
#[must_use]
pub fn es_final(estado: &str) -> bool {
    relay_core::estado::Estado::desde_legacy(normalizar(estado), ".delivery")
        .is_ok_and(|e| e.es_terminal())
}

/// Final receipt states without delivery, in any spelling: never an
/// `entrega`.
#[must_use]
pub fn es_sin_entrega(estado: &str) -> bool {
    es_final(estado) && normalizar(estado) != "closed"
}

/// Whether `receipt` is a fallen attempt: it ended as `Estado::Caido`, in
/// any spelling, and holds no `commit`. Unlike [`es_sin_entrega`] the state
/// is not final (it can be retried), but the attempt delivered nothing.
#[must_use]
pub fn is_fallen_attempt(receipt: &Value) -> bool {
    use relay_core::estado::Estado;
    let text = |key: &str| receipt.get(key).and_then(Value::as_str).unwrap_or("");
    Estado::desde_legacy(normalizar(text("status")), ".delivery") == Ok(Estado::Caido)
        && text("commit").is_empty()
}

/// Sufijo vigente (solo `.delivery`).
const SUFIJO_VIGENTE: &str = ".delivery";

/// Ids de las entregas `delivered` que registran la PR `pr`, ordenado por id.
pub fn pedidos_de_pr(base: &Connection, pr: i64) -> Result<Vec<String>, Error> {
    let mut consulta = base.prepare(
        "SELECT id FROM recibos
         WHERE sufijo = ?1
           AND json_extract(datos, '$.pr') = ?2
           AND json_extract(datos, '$.status') = 'delivered'
         ORDER BY id",
    )?;
    let filas = consulta.query_map(rusqlite::params![SUFIJO_VIGENTE, pr], |fila| fila.get(0))?;
    filas
        .collect::<Result<Vec<String>, _>>()
        .map_err(Error::Sql)
}

/// The PR an order registered and the head it stands on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegisteredPr {
    pub pr: Option<NumeroPr>,
    pub head: Option<Sha>,
}

/// PR and head of the order's last `PrAbierta` (`None` without one). An
/// event that does not name both is an error, never a missing one.
fn last_open_pr(base: &Connection, pedido: &str) -> Result<Option<(NumeroPr, Sha)>, Error> {
    #[derive(serde::Deserialize)]
    struct OpenPr {
        pr: NumeroPr,
        head: Sha,
    }
    let mut consulta = base.prepare(
        "SELECT json_extract(datos, '$.PrAbierta') FROM eventos
         WHERE tipo = 'PrAbierta' AND pedido = ?1 ORDER BY id DESC LIMIT 1",
    )?;
    let mut filas = consulta.query(rusqlite::params![pedido])?;
    let Some(fila) = filas.next()? else {
        return Ok(None);
    };
    let cuerpo = fila.get::<_, Option<String>>(0)?.unwrap_or_default();
    let abierta: OpenPr = serde_json::from_str(&cuerpo).map_err(|e| Error::Json {
        motivo: format!("{pedido}: unreadable PrAbierta: {e}"),
    })?;
    Ok(Some((abierta.pr, abierta.head)))
}

/// The head of the order's last `PrAbierta` (`None` without one): the one
/// current head of the order (RONDA-POR-HEAD). A gate verdict, a reviewer
/// verdict, the signature and the merge all match it.
pub fn head_vigente(base: &Connection, pedido: &str) -> Result<Option<String>, Error> {
    Ok(last_open_pr(base, pedido)?.map(|(_, head)| head.as_str().to_string()))
}

/// The PR of `pedido` and its head under the inbox `root`: its last
/// `PrAbierta`. The receipt answers only for an order without that event
/// (a relaunched order's rebuilt receipt loses both fields).
///
/// # Errors
/// An event DB, event or receipt field that is there but cannot be read.
pub fn registered_pr_at(root: &Path, pedido: &str) -> Result<RegisteredPr, Error> {
    let ruta = crate::ruta_db(root);
    if ruta.is_file() {
        if let Some((pr, head)) = last_open_pr(&crate::conectar(&ruta)?, pedido)? {
            return Ok(RegisteredPr {
                pr: Some(pr),
                head: Some(head),
            });
        }
    }
    let recibo = crate::receipt_at(root, pedido).unwrap_or_default();
    let campo = |clave: &str| recibo.get(clave).filter(|v| !v.is_null()).cloned();
    let ilegible = |e: serde_json::Error| Error::Json {
        motivo: format!("{pedido}: unreadable PR in the receipt: {e}"),
    };
    Ok(RegisteredPr {
        pr: campo("pr")
            .map(serde_json::from_value)
            .transpose()
            .map_err(ilegible)?,
        head: campo("pr_head")
            .or_else(|| campo("commit"))
            .map(serde_json::from_value)
            .transpose()
            .map_err(ilegible)?,
    })
}

/// [`head_vigente`] under the inbox `root`; `None` without an event DB
/// (it is never created here) or on a read failure.
#[must_use]
pub fn head_vigente_at(root: &Path, pedido: &str) -> Option<String> {
    let base = crate::connect_if_present(&crate::ruta_db(root))?;
    head_vigente(&base, pedido).ok().flatten()
}

/// Whether `pedido` ever delivered `head` under the inbox `root`: any of its
/// `Entregado` events, from any attempt. `false` without an event DB or on a
/// read failure.
#[must_use]
pub fn delivered_at(root: &Path, pedido: &str, head: &str) -> bool {
    crate::connect_if_present(&crate::ruta_db(root)).is_some_and(|base| {
        base.query_row(
            "SELECT EXISTS(SELECT 1 FROM eventos WHERE tipo = 'Entregado' AND pedido = ?1
              AND json_extract(datos, '$.Entregado.head') = ?2)",
            rusqlite::params![pedido, head],
            |fila| fila.get(0),
        )
        .unwrap_or(false)
    })
}

/// `(pedido, pr, rama, estado)` of every pedido of `ticket` whose
/// projection registers a PR, newest pedido first by id.
///
/// The projection (`pedidos`) is the surviving record of a registered PR:
/// a requeued pedido's fresh queue document drops `pr`/`pr_branch` from
/// its receipt, but `Pedido::pr` and `Pedido::rama` stay in the projection
/// across the return and the requeue. Orders without a registered PR (or
/// with an empty branch) are skipped; the caller decides which order
/// lends its branch (newest wins, retired orders never do).
pub fn prs_of_ticket(
    base: &Connection,
    ticket: &str,
) -> Result<Vec<(String, u64, String, relay_core::estado::Estado)>, Error> {
    let mut consulta = base.prepare(
        "SELECT id FROM pedidos
          WHERE json_extract(datos, '$.ticket') = ?1 ORDER BY id DESC",
    )?;
    let ids = consulta
        .query_map([ticket], |fila| fila.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(Error::Sql)?;
    let mut out = Vec::new();
    for id in ids {
        let pid = match relay_core::ids::PedidoId::nuevo(id.clone()) {
            Ok(pid) => pid,
            Err(_) => continue,
        };
        let Some(pedido) = crate::proyeccion::leer(base, &pid)? else {
            continue;
        };
        if let Some(pr) = pedido.pr() {
            if !pedido.rama().is_empty() {
                out.push((
                    id,
                    pr.get(),
                    pedido.rama().to_string(),
                    pedido.estado().clone(),
                ));
            }
        }
    }
    Ok(out)
}

/// [`prs_of_ticket`] under the inbox `root`; empty without an event DB
/// (it is never created here) or on a read failure.
#[must_use]
pub fn prs_of_ticket_at(
    root: &Path,
    ticket: &str,
) -> Vec<(String, u64, String, relay_core::estado::Estado)> {
    let Some(base) = crate::connect_if_present(&crate::ruta_db(root)) else {
        return Vec::new();
    };
    prs_of_ticket(&base, ticket).unwrap_or_default()
}

/// Instant of the last `PrAbierta` that registered `head` of `pedido`
/// (`None` without one): the clock of the head's review round starts there.
pub fn pr_abierta_ts(base: &Connection, pedido: &str, head: &str) -> Option<String> {
    let mut consulta = base
        .prepare(
            "SELECT ts FROM eventos WHERE tipo = 'PrAbierta' AND pedido = ?1
             AND json_extract(datos, '$.PrAbierta.head') = ?2 ORDER BY id DESC LIMIT 1",
        )
        .ok()?;
    consulta
        .query_row(rusqlite::params![pedido, head], |fila| fila.get(0))
        .ok()
}

/// The approved head of an approval row (`Approved`, or a legacy `Firmada`
/// read the same way): one SQL expression over `datos`.
pub(crate) const HEAD_APROBADO: &str =
    "COALESCE(json_extract(datos, '$.Approved.head'), json_extract(datos, '$.Firmada.head'))";

/// Whether the order already carries an approval (`Approved`, or a legacy
/// `Firmada`) at `head`: writers skip covered orders instead of stacking a
/// redundant row.
pub fn aprobada_cubre(base: &Connection, pedido: &str, head: &str) -> Result<bool, Error> {
    let n: i64 = base.query_row(
        &format!(
            "SELECT COUNT(*) FROM eventos
             WHERE tipo IN ('Approved', 'Firmada') AND pedido = ?1 AND {HEAD_APROBADO} = ?2"
        ),
        rusqlite::params![pedido, head],
        |fila| fila.get(0),
    )?;
    Ok(n > 0)
}

/// Every approval the log holds (`Approved`, or the legacy `Firmada`) as
/// `{pedido, head, source, actor, nota, ts}`, oldest first. `source` is the
/// stored one; a legacy row is read the way
/// [`relay_core::evento::ApprovalSource::de_firmante`] reads it. The legacy
/// `RevisionPm` is not an approval (SU-9: the PM's review no longer
/// approves), so it is never read here. A row without a head is skipped:
/// it settles nothing.
pub fn aprobaciones(base: &Connection) -> Result<Vec<Value>, Error> {
    let mut consulta = base.prepare(
        "SELECT pedido, actor, ts, datos FROM eventos
         WHERE tipo IN ('Approved', 'Firmada') ORDER BY id",
    )?;
    let filas = consulta.query_map([], |fila| {
        Ok((
            fila.get::<_, String>(0)?,
            fila.get::<_, String>(1)?,
            fila.get::<_, String>(2)?,
            fila.get::<_, String>(3)?,
        ))
    })?;
    let mut out = Vec::new();
    for fila in filas {
        let (pedido, actor, ts, texto) = fila.map_err(Error::Sql)?;
        let datos: Value = serde_json::from_str(&texto).map_err(|e| Error::Json {
            motivo: e.to_string(),
        })?;
        // One reader of what an approval row means: the typed event already
        // folds the legacy `Firmada` into it.
        let Ok(evento) = serde_json::from_value::<relay_core::evento::Evento>(datos.clone()) else {
            continue;
        };
        let Some((head, source)) = evento.aprobacion() else {
            continue;
        };
        out.push(json!({
            "pedido": pedido, "head": head.as_str(), "source": source.as_str(),
            "actor": actor,
            "nota": datos.get(evento.nombre()).and_then(|cuerpo| cuerpo.get("nota")).cloned(),
            "ts": ts,
        }));
    }
    Ok(out)
}

/// Last typed event of the order (`tipo, actor, ts` by row id, `None`
/// without rows). The merge veto reads it just before the push together
/// with the projected state: a state off `EnColaMerge` withdraws the row,
/// and the event names it. A read failure is an error, so the veto fails
/// closed on it.
pub fn ultimo_evento(
    base: &Connection,
    pedido: &str,
) -> Result<Option<(String, String, String)>, Error> {
    let mut consulta = base.prepare(
        "SELECT tipo, actor, ts FROM eventos WHERE pedido = ?1 ORDER BY id DESC LIMIT 1",
    )?;
    let mut filas = consulta.query_map(rusqlite::params![pedido], |fila| {
        Ok((fila.get(0)?, fila.get(1)?, fila.get(2)?))
    })?;
    match filas.next() {
        None => Ok(None),
        Some(fila) => fila.map(Some).map_err(Error::Sql),
    }
}

/// Start stamp (`ts`) of the order's current attempt: the newest
/// `Lanzado`/`Reintentado` (queued) or `Arrancado` (session opened)
/// event. A correction reuses the same order id, so the first attempt's
/// stamps must not stand in for the attempt in course
/// (DEV-CAIDO-EN-CORRECCION).
pub fn ultimo_inicio_intento(base: &Connection, pedido: &str) -> Option<String> {
    ultimo_inicio_intento_tipo(base, pedido).map(|(ts, _tipo)| ts)
}

/// Like [`ultimo_inicio_intento`], but also returns the type of that
/// newest attempt-start event: `Lanzado`/`Reintentado` mean the attempt
/// in course has not opened a session yet (no `Arrancado`), so a cut
/// mark left by an earlier attempt's session cannot be judged against
/// it (CORTE-DE-OTRO-INTENTO).
pub fn ultimo_inicio_intento_tipo(base: &Connection, pedido: &str) -> Option<(String, String)> {
    let mut consulta = base
        .prepare(
            "SELECT ts, tipo FROM eventos WHERE pedido = ?1 \
             AND tipo IN ('Lanzado', 'Reintentado', 'Arrancado') ORDER BY id DESC LIMIT 1",
        )
        .ok()?;
    consulta
        .query_row([pedido], |fila| Ok((fila.get(0)?, fila.get(1)?)))
        .ok()
}

/// Close stamp (`ts`) of the order: the newest `Cerrado` event, when the
/// order reached it. The death reap compares it against another attempt's
/// start to tell a superseded twin from a relaunch after the close.
pub fn ultimo_cierre(base: &Connection, pedido: &str) -> Option<String> {
    let mut consulta = base
        .prepare(
            "SELECT ts FROM eventos WHERE pedido = ?1 \
             AND tipo = 'Cerrado' ORDER BY id DESC LIMIT 1",
        )
        .ok()?;
    consulta.query_row([pedido], |fila| fila.get(0)).ok()
}

/// Event families that never move an order: mailbox traffic and notice
/// bookkeeping (`mensaje.*`, `aviso.*`). The motor's event wake ignores
/// them (MOTOR-SIN-PASADA T1): about four of every five rows are these.
pub const PREFIJOS_SIN_PEDIDO: [&str; 2] = ["mensaje.", "aviso."];

/// Highest event id, 0 on an empty log: the motor's starting cursor.
pub fn ultimo_id_evento(base: &Connection) -> Result<i64, Error> {
    Ok(base.query_row("SELECT COALESCE(MAX(id), 0) FROM eventos", [], |f| f.get(0))?)
}

/// Tickets touched by order events after id `desde` (MOTOR-SIN-PASADA
/// T1), with the new cursor: the highest id read, or `desde` when none.
/// A rowid range scan: O(new rows), whatever the log size. Rows in
/// [`PREFIJOS_SIN_PEDIDO`] advance the cursor but name no ticket.
pub fn tickets_desde(base: &Connection, desde: i64) -> Result<(i64, BTreeSet<String>), Error> {
    let mut consulta = base.prepare("SELECT id, tipo, ticket FROM eventos WHERE id > ?1")?;
    let filas = consulta.query_map(rusqlite::params![desde], |fila| {
        Ok((
            fila.get::<_, i64>(0)?,
            fila.get::<_, String>(1)?,
            fila.get::<_, Option<String>>(2)?,
        ))
    })?;
    let mut cursor = desde;
    let mut tickets = BTreeSet::new();
    for fila in filas {
        let (id, tipo, ticket) = fila?;
        cursor = cursor.max(id);
        if PREFIJOS_SIN_PEDIDO.iter().any(|p| tipo.starts_with(p)) {
            continue;
        }
        if let Some(t) = ticket.filter(|t| !t.is_empty()) {
            tickets.insert(t);
        }
    }
    Ok((cursor, tickets))
}

/// Requests with an event past `desde`, and the new cursor (the highest
/// id seen): the drainer's enqueue sweep reads which PRs changed.
pub fn pedidos_desde(base: &Connection, desde: i64) -> Result<(i64, BTreeSet<String>), Error> {
    let mut consulta = base.prepare("SELECT id, tipo, pedido FROM eventos WHERE id > ?1")?;
    let filas = consulta.query_map(rusqlite::params![desde], |fila| {
        Ok((
            fila.get::<_, i64>(0)?,
            fila.get::<_, String>(1)?,
            fila.get::<_, String>(2)?,
        ))
    })?;
    let mut cursor = desde;
    let mut pedidos = BTreeSet::new();
    for fila in filas {
        let (id, tipo, pedido) = fila?;
        cursor = cursor.max(id);
        if !PREFIJOS_SIN_PEDIDO.iter().any(|p| tipo.starts_with(p)) {
            pedidos.insert(pedido);
        }
    }
    Ok((cursor, pedidos))
}

/// Whether an `Approved` was recorded past `desde`: an approval the
/// drainer's enqueue sweep has not read yet.
pub fn approved_since(base: &Connection, desde: i64) -> Result<bool, Error> {
    let n: i64 = base.query_row(
        "SELECT EXISTS(SELECT 1 FROM eventos WHERE id > ?1 AND tipo = 'Approved')",
        rusqlite::params![desde],
        |fila| fila.get(0),
    )?;
    Ok(n > 0)
}

/// Whether the order already carries a `Mergeada` event (the close of a
/// forge-merged PR records it when missing, before `Cerrado`).
pub fn mergeada_registrada(base: &Connection, pedido: &str) -> Result<bool, Error> {
    let n: i64 = base.query_row(
        "SELECT COUNT(*) FROM eventos WHERE tipo = 'Mergeada' AND pedido = ?1",
        rusqlite::params![pedido],
        |fila| fila.get(0),
    )?;
    Ok(n > 0)
}

/// Last `GateTerminado` verdict of the order (`head`, `verde`), if any.
/// MERGE-REENCOLAR-MISMO-HEAD reads it to tell a merge red (the verdict
/// that returned the order) from a review `Devuelto`: the JSON booleans
/// are parsed in Rust, never compared inside SQL.
pub fn ultimo_gate_terminado(
    base: &Connection,
    pedido: &str,
) -> Result<Option<(String, bool)>, Error> {
    let mut consulta = base.prepare(
        "SELECT datos FROM eventos
         WHERE pedido = ?1 AND tipo = 'GateTerminado' ORDER BY id DESC LIMIT 1",
    )?;
    let mut filas = consulta.query_map(rusqlite::params![pedido], |fila| {
        let texto: String = fila.get(0)?;
        Ok(texto)
    })?;
    let Some(fila) = filas.next() else {
        return Ok(None);
    };
    let texto = fila.map_err(Error::Sql)?;
    let datos: Value = serde_json::from_str(&texto).map_err(|e| Error::Json {
        motivo: e.to_string(),
    })?;
    let veredicto = &datos["GateTerminado"];
    match (
        veredicto.get("head").and_then(Value::as_str),
        veredicto.get("verde").and_then(Value::as_bool),
    ) {
        (Some(head), Some(verde)) => Ok(Some((head.to_string(), verde))),
        _ => Ok(None),
    }
}

/// Last event that can return the order, newest first: a `Devuelto` (with
/// its cause in the body) or a `GateTerminado` (the merge gate's verdict,
/// green or red). ROJO-MERGE-A-DEV reads it to tell which return is
/// pending: a red gate has no `Devuelto` of its own, so the cause is
/// derived from the event, never from a field.
pub fn ultimo_retorno(base: &Connection, pedido: &str) -> Result<Option<(String, Value)>, Error> {
    let mut consulta = base.prepare(
        "SELECT tipo, datos FROM eventos
         WHERE pedido = ?1 AND tipo IN ('Devuelto','GateTerminado') ORDER BY id DESC LIMIT 1",
    )?;
    let mut filas = consulta.query_map(rusqlite::params![pedido], |fila| {
        Ok((fila.get::<_, String>(0)?, fila.get::<_, String>(1)?))
    })?;
    let Some(fila) = filas.next() else {
        return Ok(None);
    };
    let (tipo, texto) = fila.map_err(Error::Sql)?;
    let datos: Value = serde_json::from_str(&texto).map_err(|e| Error::Json {
        motivo: e.to_string(),
    })?;
    Ok(Some((tipo, datos)))
}

/// Reds of the merge gate over `head` for the order: one `GateTerminado`
/// in red per red. MERGE-REENCOLAR-MISMO-HEAD caps the requeues per head
/// at two, so the third red has no way back.
pub fn rojos_merge(base: &Connection, pedido: &str, head: &str) -> Result<u64, Error> {
    let mut consulta = base.prepare(
        "SELECT datos FROM eventos
         WHERE pedido = ?1 AND tipo = 'GateTerminado' ORDER BY id",
    )?;
    let filas = consulta.query_map(rusqlite::params![pedido], |fila| {
        let texto: String = fila.get(0)?;
        Ok(texto)
    })?;
    let mut rojos = 0u64;
    for fila in filas {
        let texto = fila.map_err(Error::Sql)?;
        let datos: Value = serde_json::from_str(&texto).map_err(|e| Error::Json {
            motivo: e.to_string(),
        })?;
        let veredicto = &datos["GateTerminado"];
        if veredicto.get("head").and_then(Value::as_str) == Some(head)
            && veredicto.get("verde").and_then(Value::as_bool) == Some(false)
        {
            rojos += 1;
        }
    }
    Ok(rojos)
}

/// Ids con recibo vigente no final, ordenados.
pub fn vivos(base: &Connection) -> Result<Vec<String>, Error> {
    let mut consulta = base.prepare(&format!(
        "SELECT id FROM recibos
         WHERE sufijo = ?1
           AND json_extract(datos, '$.status') NOT IN ({})
         ORDER BY id",
        finales_sql()
    ))?;
    let filas = consulta.query_map([SUFIJO_VIGENTE], |fila| fila.get(0))?;
    filas
        .collect::<Result<Vec<String>, _>>()
        .map_err(Error::Sql)
}

/// `status` of the `recibos` table row for `id`, if any: read straight
/// from the table, never through the file fallback.
pub fn estado_fila(base: &Connection, id: &str) -> Option<String> {
    let mut consulta = base
        .prepare("SELECT datos FROM recibos WHERE id = ?1")
        .ok()?;
    let texto: String = consulta
        .query_map([id], |fila| fila.get(0))
        .ok()?
        .filter_map(|r| r.ok())
        .next()?;
    let datos: serde_json::Value = serde_json::from_str(&texto).ok()?;
    datos
        .get("status")
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

/// Every `(key, json)` row of `sql`, in the query's own row order: column 0
/// as the key text, column 1 parsed as JSON. SQL failures map to
/// [`Error::Sql`]; a document `serde_json` rejects maps to [`Error::Json`].
/// This is the one read skeleton the receipt and mailbox enumerations share.
pub(crate) fn json_rows(
    base: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<(String, Value)>, Error> {
    let mut consulta = base.prepare(sql)?;
    let filas = consulta.query_map(params, |fila| {
        let key: String = fila.get(0)?;
        let text: String = fila.get(1)?;
        Ok((key, text))
    })?;
    let mut salida = Vec::new();
    for fila in filas {
        let (key, text) = fila?;
        let data: Value = serde_json::from_str(&text).map_err(|e| Error::Json {
            motivo: e.to_string(),
        })?;
        salida.push((key, data));
    }
    Ok(salida)
}

/// One queue-stage row of the `recibos` table: every suffix except the
/// current `.delivery`, so the engine reads the queue from the table.
#[derive(Debug, Clone, PartialEq)]
pub struct QueueRow {
    /// Receipt id (table key).
    pub id: String,
    /// Stored file suffix (`.json`, `.json.claim`, …).
    pub suffix: String,
    /// Stored queue document.
    pub data: Value,
    /// Row timestamp (`ts` column), the projection instant.
    pub ts: String,
}

/// Every queue-stage row, ordered by id (one row per id: the PK is `id`).
pub fn queue_rows(base: &Connection) -> Result<Vec<QueueRow>, Error> {
    let mut consulta = base.prepare(
        "SELECT id, sufijo, datos, ts FROM recibos
          WHERE sufijo <> ?1
          ORDER BY id",
    )?;
    let filas = consulta.query_map([SUFIJO_VIGENTE], |fila| {
        let id: String = fila.get(0)?;
        let suffix: String = fila.get(1)?;
        let texto: String = fila.get(2)?;
        let ts: String = fila.get(3)?;
        let data: Value = serde_json::from_str(&texto).map_err(|_| {
            rusqlite::Error::FromSqlConversionFailure(
                2,
                rusqlite::types::Type::Text,
                "queue row is not JSON".into(),
            )
        })?;
        Ok(QueueRow {
            id,
            suffix,
            data,
            ts,
        })
    })?;
    filas.collect::<Result<Vec<_>, _>>().map_err(Error::Sql)
}

/// Every `.delivery` row by id, ordered.
pub fn delivery_rows(base: &Connection) -> Result<BTreeMap<String, Value>, Error> {
    let mut consulta = base.prepare(
        "SELECT id, datos FROM recibos
          WHERE sufijo = ?1
          ORDER BY id",
    )?;
    let filas = consulta.query_map([SUFIJO_VIGENTE], |fila| {
        let id: String = fila.get(0)?;
        let texto: String = fila.get(1)?;
        let data: Value = serde_json::from_str(&texto).map_err(|_| {
            rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                "delivery row is not JSON".into(),
            )
        })?;
        Ok((id, data))
    })?;
    filas
        .collect::<Result<BTreeMap<_, _>, _>>()
        .map_err(Error::Sql)
}

/// File suffix of the `recibos` row for `id`, if any: queue-stage
/// readers judge the stage from the row, not from a file name.
pub fn row_suffix(base: &Connection, id: &str) -> Option<String> {
    let mut consulta = base
        .prepare("SELECT sufijo FROM recibos WHERE id = ?1")
        .ok()?;
    consulta.query_row([id], |fila| fila.get(0)).ok()
}

/// Next free `eventos.id`, read inside the writer's own `Immediate`
/// transaction by the writers of this crate (`Origen::resolver`, `gate`,
/// `merge_auto`): the numbering of `eventos.origen` lives only here, and
/// only inside that transaction — reading it beforehand races other
/// writers onto the same origin. Not public API.
pub(crate) fn next_event_id(base: &Connection) -> Result<i64, Error> {
    Ok(
        base.query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM eventos", [], |fila| {
            fila.get(0)
        })?,
    )
}

/// Projection timestamp (`ts` column) of the `recibos` row for `id`, if
/// any: the stuck clock of a receipt whose file is gone.
pub fn row_ts(base: &Connection, id: &str) -> Option<String> {
    let mut consulta = base.prepare("SELECT ts FROM recibos WHERE id = ?1").ok()?;
    consulta.query_row([id], |fila| fila.get(0)).ok()
}

/// Every receipt id in the table, ordered: readers take their id set
/// from here, so no traversal leaves relay-log.
pub fn ids_recibos(base: &Connection) -> Result<Vec<String>, Error> {
    let mut consulta = base.prepare("SELECT id FROM recibos ORDER BY id")?;
    let filas = consulta.query_map([], |fila| fila.get(0))?;
    filas
        .collect::<Result<Vec<String>, _>>()
        .map_err(Error::Sql)
}

/// Every receipt as `(id, content hash)`, ordered by id: what a reader
/// fingerprints to notice a receipt changed without reading its body.
pub fn huellas_recibos(base: &Connection) -> Result<Vec<(String, String)>, Error> {
    let mut consulta = base.prepare("SELECT id, huella FROM recibos ORDER BY id")?;
    let filas = consulta.query_map([], |fila| Ok((fila.get(0)?, fila.get(1)?)))?;
    filas
        .collect::<Result<Vec<(String, String)>, _>>()
        .map_err(Error::Sql)
}

/// Every gate result row, oldest first: the `datos` of each
/// `gate.finished` event, in arrival order.
pub fn gate_rows(base: &Connection) -> Result<Vec<Value>, Error> {
    let mut consulta =
        base.prepare("SELECT datos, modo FROM eventos WHERE tipo = ?1 ORDER BY id")?;
    let filas = consulta.query_map([crate::gate::TIPO], gate_row)?;
    filas.collect::<Result<Vec<_>, _>>().map_err(Error::Sql)
}

/// Gate rows for a summary view: the newest `ultimas` (all when `None`)
/// whose run start is at or after `desde` (all when `None`), oldest first,
/// without the per-test list and the other bulky keys (`pruebas`,
/// `avisos`, `comando`). A full run's `pruebas` is ~250 KB: a panel that
/// read every row with it parsed tens of MB per refresh to show a verdict.
/// SQLite drops the keys and applies the window before any row reaches
/// Rust, so the cost follows the window, not the history.
pub fn gate_rows_resumen(
    base: &Connection,
    desde: Option<&str>,
    ultimas: Option<usize>,
) -> Result<Vec<Value>, Error> {
    let tope = ultimas.map_or(-1, |n| i64::try_from(n).unwrap_or(i64::MAX));
    let mut consulta = base.prepare(
        "SELECT json_remove(datos, '$.pruebas', '$.avisos', '$.comando'), modo
           FROM eventos WHERE tipo = ?1 AND ts >= ?2
          ORDER BY id DESC LIMIT ?3",
    )?;
    let filas = consulta.query_map(
        rusqlite::params![crate::gate::TIPO, desde.unwrap_or(""), tope],
        gate_row,
    )?;
    let mut filas = filas.collect::<Result<Vec<_>, _>>().map_err(Error::Sql)?;
    filas.reverse();
    Ok(filas)
}

/// One gate row: its `datos` payload with `modo` sourced from the
/// generated `modo` column (FUENTE-UNICA-S8), never dug out of the JSON:
/// a row whose column is NULL carries no `modo` key here either.
/// Summary gate rows (see [`gate_rows_resumen`]) newer than event id
/// `tras` and at or after `desde`, oldest first, each with its event id: a
/// live reader keeps the last id and only ever parses the rows after it
/// (SQLite parses a row's whole JSON to drop the bulky keys).
pub fn gate_rows_resumen_tras(
    base: &Connection,
    desde: &str,
    tras: i64,
) -> Result<Vec<(i64, Value)>, Error> {
    let mut consulta = base.prepare(
        "SELECT json_remove(datos, '$.pruebas', '$.avisos', '$.comando'), modo, id
           FROM eventos WHERE tipo = ?1 AND ts >= ?2 AND id > ?3
          ORDER BY id",
    )?;
    let filas = consulta.query_map(rusqlite::params![crate::gate::TIPO, desde, tras], |f| {
        Ok((f.get::<_, i64>(2)?, gate_row(f)?))
    })?;
    filas.collect::<Result<Vec<_>, _>>().map_err(Error::Sql)
}

fn gate_row(fila: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let texto: String = fila.get(0)?;
    let modo: Option<String> = fila.get(1)?;
    let mut valor: Value = serde_json::from_str(&texto).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            "gate event datos is not JSON".into(),
        )
    })?;
    if let Some(mapa) = valor.as_object_mut() {
        match modo {
            Some(m) => {
                mapa.insert("modo".to_string(), Value::String(m));
            }
            None => {
                mapa.remove("modo");
            }
        }
    }
    Ok(valor)
}

/// Gate rows of one mode (`completa`, `incremental`, …), oldest first:
/// the `modo` column decides, through `idx_eventos_modo`.
pub fn gate_rows_modo(base: &Connection, modo: &str) -> Result<Vec<Value>, Error> {
    let mut consulta =
        base.prepare("SELECT datos, modo FROM eventos WHERE tipo = ?1 AND modo = ?2 ORDER BY id")?;
    let filas = consulta.query_map(rusqlite::params![crate::gate::TIPO, modo], gate_row)?;
    filas.collect::<Result<Vec<_>, _>>().map_err(Error::Sql)
}

// Consultas con nombre para `relay db` (una sentencia indexada con `LIMIT ?`).
fn a_json(celda: rusqlite::types::Value) -> Value {
    match celda {
        rusqlite::types::Value::Null => Value::Null,
        rusqlite::types::Value::Integer(n) => Value::from(n),
        rusqlite::types::Value::Real(f) => Value::from(f),
        rusqlite::types::Value::Text(s) => Value::String(s),
        rusqlite::types::Value::Blob(b) => Value::String(String::from_utf8_lossy(&b).into_owned()),
    }
}

fn todas(base: &Connection, sql: &str, p: &[&dyn rusqlite::ToSql]) -> Result<Vec<Value>, Error> {
    let mut consulta = base.prepare(sql)?;
    let nombres: Vec<String> = (0..consulta.column_count())
        .map(|i| consulta.column_name(i).map(str::to_string))
        .collect::<Result<_, _>>()?;
    let mut filas = consulta.query(p)?;
    let mut salida = Vec::new();
    while let Some(fila) = filas.next()? {
        let mut objeto = Map::new();
        for (i, nombre) in nombres.iter().enumerate() {
            objeto.insert(nombre.clone(), a_json(fila.get(i)?));
        }
        salida.push(Value::Object(objeto));
    }
    Ok(salida)
}

fn json_por_id(base: &Connection, tabla: &str, id: &str) -> Result<Option<Value>, Error> {
    use rusqlite::OptionalExtension as _;
    let sql = format!("SELECT datos FROM {tabla} WHERE id = ?1");
    let texto: Option<String> = base
        .prepare(&sql)?
        .query_row([id], |fila| fila.get(0))
        .optional()?;
    texto
        .map(|t| {
            serde_json::from_str(&t).map_err(|e| Error::Json {
                motivo: e.to_string(),
            })
        })
        .transpose()
}

/// Bodies of the `tipo` events of `pedido`, oldest first: the event store
/// stays the single owner of its SQL (REWORK-POR-MOTOR reads `Devuelto`
/// and `Revisado` through here).
pub fn cuerpos_de_tipo(base: &Connection, pedido: &str, tipo: &str) -> Result<Vec<Value>, Error> {
    let mut consulta =
        base.prepare("SELECT datos FROM eventos WHERE pedido = ?1 AND tipo = ?2 ORDER BY id")?;
    let filas = consulta.query_map([pedido, tipo], |f| f.get::<_, String>(0))?;
    let mut salida = Vec::new();
    for fila in filas {
        let valor: Value = serde_json::from_str(&fila?).map_err(|e| Error::Json {
            motivo: e.to_string(),
        })?;
        if let Some(cuerpo) = valor.get(tipo) {
            salida.push(cuerpo.clone());
        }
    }
    Ok(salida)
}

/// Event types of `pedido`, oldest first: the order of the store, so a
/// reader can tell which fact immediately precedes another (the rework
/// reads whether a supervisor return answers an escalation).
pub fn tipos_de_eventos(base: &Connection, pedido: &str) -> Result<Vec<String>, Error> {
    let mut consulta = base.prepare("SELECT tipo FROM eventos WHERE pedido = ?1 ORDER BY id")?;
    let filas = consulta.query_map([pedido], |f| f.get::<_, String>(0))?;
    let mut salida = Vec::new();
    for fila in filas {
        salida.push(fila?);
    }
    Ok(salida)
}

/// Línea del pedido: eventos por instante, estado de la proyección y recibo.
pub fn linea_pedido(base: &Connection, pedido: &str, limite: i64) -> Result<Value, Error> {
    let mut eventos = todas(
        base,
        "SELECT id, pedido, ticket, intento, tipo, pr, actor, ts, origen
         FROM v_pedido WHERE pedido = ?1 ORDER BY id LIMIT ?2",
        rusqlite::params![pedido, limite],
    )?;
    // Read migration: old rows keep their offset in the store; the reader
    // compares and prints them in UTC.
    ordenar_por_ts(&mut eventos);
    for evento in &mut eventos {
        normalizar_ts(evento);
    }
    let proyeccion = json_por_id(base, "pedidos", pedido)?;
    let recibo = json_por_id(base, "recibos", pedido)?.unwrap_or(Value::Null);
    let estado = proyeccion
        .as_ref()
        .and_then(|p| p.get("estado"))
        .cloned()
        .unwrap_or(Value::Null);
    Ok(json!({"pedido": pedido, "estado": estado, "recibo": recibo, "eventos": eventos}))
}

/// Intentos del ticket con sus PRs y el estado derivado de cada uno.
pub fn resumen_ticket(base: &Connection, ticket: &str, limite: i64) -> Result<Value, Error> {
    let filas = todas(
        base,
        "SELECT pedido, pr, estado FROM v_ticket WHERE ticket = ?1 ORDER BY evento_id LIMIT ?2",
        rusqlite::params![ticket, limite],
    )?;
    let mut intentos: Vec<(String, Value, Vec<i64>)> = Vec::new();
    for fila in &filas {
        let pedido = fila
            .get("pedido")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if intentos.iter().all(|(p, _, _)| p != &pedido) {
            let estado = fila.get("estado").cloned().unwrap_or(Value::Null);
            intentos.push((pedido.clone(), estado, Vec::new()));
        }
        if let Some(pr) = fila.get("pr").and_then(Value::as_i64) {
            if let Some((_, _, prs)) = intentos.iter_mut().find(|(p, _, _)| p == &pedido) {
                if !prs.contains(&pr) {
                    prs.push(pr);
                }
            }
        }
    }
    let intentos: Vec<Value> = intentos
        .into_iter()
        .map(|(pedido, estado, mut prs)| {
            prs.sort_unstable();
            json!({"pedido": pedido, "estado": estado, "prs": prs})
        })
        .collect();
    Ok(json!({"ticket": ticket, "intentos": intentos}))
}

/// La PR: pedidos y aprobaciones (`Approved`, o la `Firmada` vieja).
pub fn resumen_pr(base: &Connection, pr: i64, limite: i64) -> Result<Value, Error> {
    let mut filas = todas(
        base,
        "SELECT pedido, tipo, actor, ts, origen
         FROM v_pr WHERE pr = ?1 ORDER BY evento_id LIMIT ?2",
        rusqlite::params![pr, limite],
    )?;
    ordenar_por_ts(&mut filas);
    for fila in &mut filas {
        normalizar_ts(fila);
    }
    let mut pedidos: Vec<String> = Vec::new();
    let mut firmas: Vec<Value> = Vec::new();
    for fila in &filas {
        // Gate facts carry `pr` but are not requests of the PR.
        if fila.get("tipo").and_then(Value::as_str) == Some(crate::gate::TIPO) {
            continue;
        }
        let pedido = fila
            .get("pedido")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if !pedidos.contains(&pedido) {
            pedidos.push(pedido.clone());
        }
        if matches!(
            fila.get("tipo").and_then(Value::as_str),
            Some("Approved" | "Firmada")
        ) {
            firmas.push(json!({
                "pedido": pedido,
                "actor": fila.get("actor").cloned().unwrap_or(Value::Null),
                "ts": fila.get("ts").cloned().unwrap_or(Value::Null),
                "origen": fila.get("origen").cloned().unwrap_or(Value::Null),
            }));
        }
    }
    Ok(json!({"pr": pr, "pedidos": pedidos, "firmas": firmas}))
}

/// Encargos abiertos del buzón con su objeto (misma que usará turn-end).
pub fn pendientes_de(base: &Connection, para: &str, limite: i64) -> Result<Value, Error> {
    let filas = todas(
        base,
        "SELECT para, id, de, abierta_ts, objeto, desde, head
         FROM v_pendientes WHERE para = ?1 ORDER BY abierta_ts LIMIT ?2",
        rusqlite::params![para, limite],
    )?;
    Ok(json!({"para": para, "pendientes": filas}))
}

/// Event kinds that only record reading or bookkeeping: they say nothing new
/// happened, so a state probe repeated across them is still polling.
const SIN_NOVEDAD: &[&str] = &[
    "mensaje.ack",
    "mensaje.archivado",
    "mensaje.anotado",
    "aviso.visto",
    "aviso.despertado",
];

/// Highest event id that records something new (a message, a receipt, a
/// gate, a lifecycle step): the world mark of the anti-polling rule.
pub fn marca_novedad(base: &Connection) -> Result<i64, Error> {
    let marcadores = SIN_NOVEDAD
        .iter()
        .map(|_| "?")
        .collect::<Vec<_>>()
        .join(",");
    Ok(base.query_row(
        &format!("SELECT COALESCE(MAX(id), 0) FROM eventos WHERE tipo NOT IN ({marcadores})"),
        rusqlite::params_from_iter(SIN_NOVEDAD.iter()),
        |f| f.get(0),
    )?)
}
/// Recorded signatures as legacy-shaped rows (`pr`, `sha`, `por`, `fecha`,
/// plus `harness`/`sesion`/`nota` when recorded): the `Approved` of the
/// supervisor or the owner, and every legacy `Firmada`. The PM's `ok` is no
/// signature. The PR comes from the receipt of the signed order — native
/// approval events carry no PR (their generated `pr` column is NULL) — so a
/// signature whose receipt is gone answers without `pr`, like an unmapped
/// legacy row.
pub fn firmas(base: &Connection) -> Result<Vec<Value>, Error> {
    let campo = |k: &str| {
        format!(
            "COALESCE(json_extract(e.datos, '$.Approved.{k}'), \
             json_extract(e.datos, '$.Firmada.{k}'))"
        )
    };
    let mut consulta = base.prepare(&format!(
        "SELECT e.pedido, e.actor, e.ts, {}, {}, {}, {},
                json_extract(r.datos, '$.pr')
         FROM eventos e LEFT JOIN recibos r ON r.id = e.pedido
         WHERE e.tipo = 'Firmada'
            OR (e.tipo = 'Approved'
                AND json_extract(e.datos, '$.Approved.source') IN ('supervisor', 'owner'))
         ORDER BY e.ts, e.id",
        campo("head"),
        campo("harness"),
        campo("sesion"),
        campo("nota"),
    ))?;
    let filas = consulta.query_map([], |fila| {
        let pedido: String = fila.get(0)?;
        let por: String = fila.get(1)?;
        let fecha: String = fila.get(2)?;
        let sha: Option<String> = fila.get(3)?;
        let harness: Option<String> = fila.get(4)?;
        let sesion: Option<String> = fila.get(5)?;
        let nota: Option<String> = fila.get(6)?;
        let pr: Option<i64> = fila.get(7)?;
        let mut fila_json = Map::new();
        fila_json.insert("pedido".into(), json!(pedido));
        if let Some(n) = pr {
            fila_json.insert("pr".into(), json!(n));
        }
        if let Some(s) = sha {
            fila_json.insert("sha".into(), json!(s));
        }
        fila_json.insert("por".into(), json!(por));
        fila_json.insert("fecha".into(), json!(fecha));
        if let Some(h) = harness {
            fila_json.insert("harness".into(), json!(h));
        }
        if let Some(s) = sesion {
            fila_json.insert("sesion".into(), json!(s));
        }
        if let Some(n) = nota.filter(|n| !n.is_empty()) {
            fila_json.insert("nota".into(), json!(n));
        }
        Ok(Value::Object(fila_json))
    })?;
    let mut out = filas.collect::<Result<Vec<_>, _>>().map_err(Error::Sql)?;
    ordenar_por_ts(&mut out);
    for fila in &mut out {
        normalizar_ts(fila);
    }
    Ok(out)
}

/// Session registry rows as legacy-shaped objects
/// (`sesion`, `rol`, `hash`, `buzon`, `harness`).
pub fn sesiones(base: &Connection) -> Result<Vec<Value>, Error> {
    let mut consulta = base
        .prepare("SELECT sesion, rol, hash, buzon, harness, token FROM sesiones ORDER BY rowid")?;
    let filas = consulta.query_map([], |fila| {
        let sesion: String = fila.get(0)?;
        let rol: String = fila.get(1)?;
        let hash: Option<String> = fila.get(2)?;
        let buzon: Option<String> = fila.get(3)?;
        let harness: Option<String> = fila.get(4)?;
        let token: Option<String> = fila.get(5)?;
        Ok(json!({
            "sesion": sesion, "rol": rol, "hash": hash,
            "buzon": buzon, "harness": harness, "token": token,
        }))
    })?;
    filas.collect::<Result<Vec<_>, _>>().map_err(Error::Sql)
}

/// Launch records: receipts carrying a `session`, oldest first. The
/// receipt carries the launch fields, so the table row answers the keys.
pub fn lanzamientos(base: &Connection) -> Result<Vec<Value>, Error> {
    // Sorted here, not by `ORDER BY`: with the capped page cache SQLite's
    // sorter spilled the whole payload to temp files on every call (the
    // motor's busiest read, MOTOR-OCIOSO).
    let mut consulta = base.prepare(
        "SELECT ts, id, datos FROM recibos
         WHERE json_extract(datos, '$.session') IS NOT NULL",
    )?;
    let mut filas: Vec<(String, String, String)> = consulta
        .query_map([], |fila| Ok((fila.get(0)?, fila.get(1)?, fila.get(2)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    filas.sort_unstable_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    filas
        .iter()
        .map(|(_, _, t)| {
            serde_json::from_str::<Value>(t).map_err(|e| Error::Json {
                motivo: format!("launch record is not JSON: {e}"),
            })
        })
        .collect()
}

/// One JSON object per line of a frozen JSONL file; broken lines skipped.
fn filas_jsonl(ruta: &Path) -> Vec<Value> {
    std::fs::read_to_string(ruta)
        .unwrap_or_default()
        .lines()
        .filter_map(|linea| serde_json::from_str::<Value>(linea).ok())
        .filter(|v| v.is_object())
        .collect()
}

/// String key of a JSON value for union purposes (`7` and `7` compare
/// equal across int shapes).
fn texto_o_num(v: Option<&Value>) -> String {
    v.map(|n| n.to_string()).unwrap_or_default()
}

/// Opens this thread's launches pass (LANZAMIENTOS-UNA-LECTURA): while it
/// lives, every [`launches_at`] reader of the pass shares one reading per
/// root, renewed when the reading's inputs change. The engine pass
/// (`relay_engine::proyeccion::diffs::Pasada`) opens and closes it; no other
/// caller does, so outside a pass every reader still reads fresh, as today.
/// A nested open joins the pass already open.
pub fn begin_launches_pass() {
    LAUNCHES_PASS.with(|p| {
        let mut p = p.borrow_mut();
        if p.is_none() {
            *p = Some(BTreeMap::new());
        }
    });
}

/// Closes this thread's launches pass, forgetting every shared reading.
pub fn end_launches_pass() {
    LAUNCHES_PASS.with(|p| *p.borrow_mut() = None);
}

/// One remembered launch reading per resolved root, under the fingerprint
/// of its inputs.
type LaunchesMemo = BTreeMap<String, (u64, Rc<Vec<Value>>)>;

thread_local! {
    /// The open launches pass of this thread: one reading per root,
    /// remembered while its fingerprint holds (see [`launches_fingerprint`]).
    static LAUNCHES_PASS: RefCell<Option<LaunchesMemo>> = const { RefCell::new(None) };
    /// Test-level counters of actual launch readings per resolved root,
    /// like `relay_engine_base::proyeccion::conteo`: how many times this
    /// thread really read the log and the table under `root`.
    static LAUNCH_READS: RefCell<BTreeMap<String, usize>> =
        const { RefCell::new(BTreeMap::new()) };
}

/// The resolved root spelling: two spellings of one root share a reading.
fn launches_key(root: &Path) -> String {
    relay_core::fs::canonical(root)
        .unwrap_or_else(|_| root.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// Fingerprint of everything [`lanzamientos_todos`] reads under `root`:
/// the frozen log's size and mtime, plus every receipt row's `(id,
/// huella)` — `huella` is the content hash of `datos`, so a launch write
/// (a new receipt, a session recorded) changes it, and an append to the
/// log changes its size. The same receipt fingerprints the gather memo
/// (`relay_engine_base::proyeccion::huella`) already trusts.
fn launches_fingerprint(root: &Path, base: Option<&Connection>) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    match std::fs::metadata(root.join(".lanzar").join("log")) {
        Ok(m) => {
            m.len().hash(&mut h);
            m.modified().ok().hash(&mut h);
        }
        Err(_) => false.hash(&mut h),
    }
    match base {
        Some(b) => huellas_recibos(b).unwrap_or_default().hash(&mut h),
        None => false.hash(&mut h),
    }
    h.finish()
}

/// One actual reading of the launches under `root`, counted.
fn read_launches(root: &Path, base: Option<&Connection>) -> Vec<Value> {
    LAUNCH_READS.with(|c| {
        *c.borrow_mut().entry(launches_key(root)).or_default() += 1;
    });
    lanzamientos_todos(base, root)
}

/// Actual launch readings of `root` on this thread since the last
/// [`reset_launch_read_counts`].
#[must_use]
pub fn launch_read_count(root: &Path) -> usize {
    LAUNCH_READS.with(|c| c.borrow().get(&launches_key(root)).copied().unwrap_or(0))
}

/// Clears this thread's launch-reading counters.
pub fn reset_launch_read_counts() {
    LAUNCH_READS.with(|c| c.borrow_mut().clear());
}

/// The shared reading of `root` while a launches pass is open on this
/// thread: the remembered one while its fingerprint holds, else a fresh
/// reading remembered under the new fingerprint. No borrow is held while
/// reading.
fn launches_shared(root: &Path) -> Rc<Vec<Value>> {
    let clave = launches_key(root);
    let base = crate::connect_if_present(&crate::ruta_db(root));
    let huella = launches_fingerprint(root, base.as_ref());
    let recordado = LAUNCHES_PASS.with(|p| {
        p.borrow().as_ref().and_then(|m| {
            m.get(&clave)
                .filter(|(h, _)| *h == huella)
                .map(|(_, v)| Rc::clone(v))
        })
    });
    if let Some(v) = recordado {
        return v;
    }
    let v = Rc::new(read_launches(root, base.as_ref()));
    LAUNCHES_PASS.with(|p| {
        if let Some(m) = p.borrow_mut().as_mut() {
            m.insert(clave, (huella, Rc::clone(&v)));
        }
    });
    v
}

/// Every launch record under an inbox root: [`lanzamientos_todos`] over the
/// root's own base, when it exists. The one root-based reader; callers no
/// longer open the base themselves. Inside an open launches pass (the
/// engine pass opens it) the readers of the pass share one reading per
/// root, renewed after a launch or any write that changes the reading's
/// inputs; outside a pass every call reads fresh, as before.
#[must_use]
pub fn launches_at(root: &Path) -> Vec<Value> {
    if LAUNCHES_PASS.with(|p| p.borrow().is_some()) {
        (*launches_shared(root)).clone()
    } else {
        read_launches(
            root,
            crate::connect_if_present(&crate::ruta_db(root)).as_ref(),
        )
    }
}

/// Whether the receipt of `id` carries the proven-stop state
/// (`detencion: detenido`, written by the one stop door in relay-engine).
/// The prompt gates (drain, wake, watcher resume, idle push) read this one
/// fact: a stopped request's session takes no new prompt until a relaunch
/// (a new request id) replaces it.
#[must_use]
pub fn detenido_at(root: &Path, id: &str) -> bool {
    crate::receipt_at(root, id)
        .is_some_and(|r| r.get("detencion").and_then(Value::as_str) == Some("detenido"))
}

/// Whether the latest dev request of `ticket` is proven stopped (see
/// [`detenido_at`]). Reviewer entries (`REV-…`) are not the dev's request.
#[must_use]
pub fn detenido_ticket_at(root: &Path, ticket: &str) -> bool {
    fn campo<'a>(e: &'a Value, k: &str) -> Option<&'a str> {
        e.get(k).and_then(Value::as_str)
    }
    let Some(entry) = launches_at(root).into_iter().rev().find(|e| {
        campo(e, "ticket") == Some(ticket)
            && !campo(e, "id").is_some_and(|id| id.starts_with("REV-"))
    }) else {
        return false;
    };
    campo(&entry, "id").is_some_and(|id| detenido_at(root, id))
}

/// Launch records as readers knew them: `recibos` rows carrying a
/// `session` overlaid on the frozen `.lanzar/log` lines, joined by
/// request id, the table winning per key. File-only records must not
/// vanish under table-wins (a discard would orphan a live line-mate):
/// the frozen log line stays the authority for static launch fields,
/// the table row owns live receipt state. Order: log order (duplicates
/// kept), then table-only rows in table order.
#[must_use]
pub fn lanzamientos_todos(base: Option<&Connection>, raiz: &Path) -> Vec<Value> {
    // One read of the table serves both the merge and the tail below.
    let filas_tabla: Vec<Value> = base.and_then(|b| lanzamientos(b).ok()).unwrap_or_default();
    let tabla: BTreeMap<String, &Value> = filas_tabla
        .iter()
        .filter_map(|fila| {
            let id = fila.get("id").and_then(Value::as_str).map(str::to_string);
            id.map(|id| (id, fila))
        })
        .collect();
    let mut vistos = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for linea in filas_jsonl(&raiz.join(".lanzar").join("log")) {
        let id = linea
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if let Some(fila) = tabla.get(id.as_str()) {
            let mut mezcla = linea.clone();
            if let (Some(destino), Some(origen)) = (mezcla.as_object_mut(), fila.as_object()) {
                for (k, v) in origen {
                    destino.insert(k.clone(), v.clone());
                }
            }
            out.push(mezcla);
        } else {
            out.push(linea);
        }
        if !id.is_empty() {
            vistos.insert(id.to_string());
        }
    }
    for fila in &filas_tabla {
        let id = fila.get("id").and_then(Value::as_str).unwrap_or("");
        if !vistos.contains(id) {
            if !id.is_empty() {
                vistos.insert(id.to_string());
            }
            out.push(fila.clone());
        }
    }
    out
}

/// Signature rows as the readers knew them: the signature `Approved` events (and legacy `Firmada`) plus
/// the frozen `.sesiones/aprobaciones.jsonl` rows, deduped by (pr, head,
/// signer), the event winning. The event row is a superset (the importer
/// backfills every file key), so no merge is needed.
#[must_use]
pub fn firmas_todas(base: Option<&Connection>, gestion: &Path) -> Vec<Value> {
    let tabla = base.and_then(|b| firmas(b).ok()).unwrap_or_default();
    let mut vistas = std::collections::BTreeSet::new();
    for fila in &tabla {
        vistas.insert((
            texto_o_num(fila.get("pr")),
            texto_o_num(fila.get("sha")),
            texto_o_num(fila.get("por")),
        ));
    }
    let mut out = tabla;
    for fila in filas_jsonl(&gestion.join(".sesiones").join("aprobaciones.jsonl")) {
        let clave = (
            texto_o_num(fila.get("pr")),
            texto_o_num(fila.get("sha")),
            texto_o_num(fila.get("por")),
        );
        if vistas.insert(clave) {
            out.push(fila);
        }
    }
    out
}

/// Session-registry rows as the readers knew them: the `sesiones`
/// table plus frozen `.sesiones/registro.jsonl` rows, deduped by
/// (session, role), the table row winning (no merge needed).
#[must_use]
pub fn sesiones_todas(base: Option<&Connection>, gestion: &Path) -> Vec<Value> {
    let tabla = base.and_then(|b| sesiones(b).ok()).unwrap_or_default();
    let mut vistas = std::collections::BTreeSet::new();
    for fila in &tabla {
        vistas.insert((
            texto_o_num(fila.get("sesion")),
            texto_o_num(fila.get("rol")),
        ));
    }
    let mut out = tabla;
    for fila in filas_jsonl(&gestion.join(".sesiones").join("registro.jsonl")) {
        let clave = (
            texto_o_num(fila.get("sesion")),
            texto_o_num(fila.get("rol")),
        );
        if vistas.insert(clave) {
            out.push(fila);
        }
    }
    out
}

/// One reviewer fact of the log (REVISORES-AL-REGISTRAR): a lens either
/// produced a verdict (`veredicto`) or failed (`motivo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    pub pedido: String,
    pub head: String,
    pub lente: String,
    pub veredicto: Option<String>,
    pub n_hallazgos: u32,
    pub motivo: Option<String>,
    /// The lens's confidence; a legacy or failed review reads as `Low`.
    pub confidence: relay_core::evento::Confidence,
    /// Findings of severity `blocking`.
    pub n_blocking: u32,
    /// The log's stamp for the fact: when the lens answered (or fell).
    pub ts: String,
}

impl Revision {
    fn de(pedido: &str, datos: &Value, ts: &str) -> Option<Self> {
        let (tipo, cuerpo) = if let Some(c) = datos.get("Revisado") {
            ("Revisado", c)
        } else {
            ("RevisionCaida", datos.get("RevisionCaida")?)
        };
        let campo = |k: &str| cuerpo.get(k).and_then(Value::as_str).map(str::to_string);
        let cuenta = |k: &str| {
            u32::try_from(cuerpo.get(k).and_then(Value::as_u64).unwrap_or(0)).unwrap_or(u32::MAX)
        };
        let confidence = relay_core::evento::Confidence::or_low(
            campo("confidence").and_then(|c| relay_core::evento::Confidence::parse(&c)),
        );
        Some(Self {
            pedido: pedido.to_string(),
            head: campo("head")?,
            lente: campo("lente")?,
            veredicto: (tipo == "Revisado").then(|| campo("veredicto")).flatten(),
            n_hallazgos: cuenta("n_hallazgos"),
            motivo: (tipo == "RevisionCaida").then(|| campo("motivo")).flatten(),
            confidence,
            n_blocking: cuenta("n_blocking"),
            ts: ts.to_string(),
        })
    }
}

/// One `eventos` row with its payload parsed: the shared reader of the
/// reviewer queries. `sql` selects `pedido, tipo, datos, actor, ts`; a row
/// whose payload does not parse is skipped, a read failure answers empty.
struct EventRow {
    pedido: String,
    tipo: String,
    datos: Value,
    actor: String,
    ts: String,
}

fn event_rows(base: &Connection, sql: &str, filtro: &[&dyn rusqlite::ToSql]) -> Vec<EventRow> {
    let Ok(mut consulta) = base.prepare(sql) else {
        return Vec::new();
    };
    let Ok(filas) = consulta.query_map(filtro, |fila| {
        Ok((
            fila.get::<_, String>(0)?,
            fila.get::<_, String>(1)?,
            fila.get::<_, String>(2)?,
            fila.get::<_, String>(3)?,
            fila.get::<_, String>(4)?,
        ))
    }) else {
        return Vec::new();
    };
    filas
        .flatten()
        .filter_map(|(pedido, tipo, datos, actor, ts)| {
            Some(EventRow {
                datos: serde_json::from_str(&datos).ok()?,
                pedido,
                tipo,
                actor,
                ts,
            })
        })
        .collect()
}

/// Reviewer facts of one order, oldest first.
pub fn revisiones_de(base: &Connection, pedido: &str) -> Vec<Revision> {
    event_rows(
        base,
        "SELECT pedido, tipo, datos, actor, ts FROM eventos \
         WHERE tipo IN ('Revisado','RevisionCaida') AND pedido = ?1 ORDER BY id",
        &[&pedido],
    )
    .into_iter()
    .filter_map(|f| Revision::de(&f.pedido, &f.datos, &f.ts))
    .collect()
}

/// One combined verdict of the reviewers over a head (`RoundDecided`,
/// VEREDICTO-COMBINADO).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoundDecision {
    pub pedido: String,
    pub head: String,
    /// `approve`, `return`, `escalate:<class>`.
    pub decision: String,
    /// Whether it moved the order (else a shadow decision).
    pub decides: bool,
}

/// Every `RoundDecided` of the log, oldest first.
pub fn round_decisions(base: &Connection) -> Vec<RoundDecision> {
    event_rows(
        base,
        "SELECT pedido, tipo, datos, actor, ts FROM eventos \
         WHERE tipo = 'RoundDecided' ORDER BY id",
        &[],
    )
    .into_iter()
    .filter_map(|f| {
        let cuerpo = f.datos.get("RoundDecided")?;
        let campo = |k: &str| cuerpo.get(k).and_then(Value::as_str).map(str::to_string);
        Some(RoundDecision {
            head: campo("head")?,
            decision: campo("decision")?,
            decides: cuerpo.get("decides").and_then(Value::as_bool)?,
            pedido: f.pedido,
        })
    })
    .collect()
}

/// What one fact read by the reviewer metrics says (REVISORES-MEDIDOS).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewFactKind {
    /// `PrAbierta`: the order's current head is now this one.
    Head(String),
    /// `Revisado` or `RevisionCaida` of one lens.
    Lens(Revision),
    /// `Approved { source: pm }` (or the legacy `RevisionPm`): a PM `ok`
    /// over this head.
    HumanOk(String),
    /// `Devuelto`: a return of the order's current head (the actor says whose).
    Returned,
    /// `GateTerminado` over `head`.
    Gate { head: String, green: bool },
    /// `Mergeada`.
    Merged,
}

/// One fact of the reviewer metrics with its order, actor and instant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewFact {
    pub pedido: String,
    pub actor: String,
    pub ts: String,
    pub kind: ReviewFactKind,
}

/// Every fact the reviewer metrics read, oldest first: the lens verdicts,
/// the human voices (`Approved { pm }`, `RevisionPm`, `Devuelto`) and what places them on a
/// head (`PrAbierta`, `GateTerminado`, `Mergeada`). A row that does not
/// parse is skipped; a read failure answers empty.
pub fn review_facts(base: &Connection) -> Vec<ReviewFact> {
    let filas = event_rows(
        base,
        "SELECT pedido, tipo, datos, actor, ts FROM eventos \
         WHERE tipo IN ('PrAbierta','Revisado','RevisionCaida','RevisionPm', \
                        'Approved','Devuelto','GateTerminado','Mergeada') ORDER BY id",
        &[],
    );
    let mut out = Vec::new();
    for EventRow {
        pedido,
        tipo,
        datos,
        actor,
        ts,
    } in filas
    {
        let head = |k: &str| {
            datos
                .get(k)
                .and_then(|c| c.get("head"))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let kind = match tipo.as_str() {
            "PrAbierta" => head("PrAbierta").map(ReviewFactKind::Head),
            "RevisionPm" => head("RevisionPm").map(ReviewFactKind::HumanOk),
            // Since EVENTO-APROBADA `revisar ok` records `Approved { pm }`;
            // other sources are not a PM voice.
            "Approved" => (datos["Approved"].get("source").and_then(Value::as_str) == Some("pm"))
                .then(|| head("Approved"))
                .flatten()
                .map(ReviewFactKind::HumanOk),
            "Devuelto" => Some(ReviewFactKind::Returned),
            "Mergeada" => Some(ReviewFactKind::Merged),
            "GateTerminado" => head("GateTerminado").and_then(|head| {
                let green = datos["GateTerminado"].get("verde")?.as_bool()?;
                Some(ReviewFactKind::Gate { head, green })
            }),
            _ => Revision::de(&pedido, &datos, &ts).map(ReviewFactKind::Lens),
        };
        if let Some(kind) = kind {
            out.push(ReviewFact {
                pedido,
                actor,
                ts,
                kind,
            });
        }
    }
    out
}

/// One `Escalated` of the log and the act that resolved it, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Escalada {
    /// Order the escalation is about.
    pub pedido: String,
    /// Instant the `Escalated` event was recorded.
    pub escalado: String,
    /// Instant of the act that resolved it: the supervisor's approve or
    /// return, or a discard, merge or close of the order after it.
    pub resuelto: Option<String>,
}

/// The orders merged to main, once each, oldest first.
pub fn mergeados(base: &Connection) -> Vec<String> {
    let filas = event_rows(
        base,
        "SELECT pedido, tipo, datos, actor, ts FROM eventos \
         WHERE tipo = 'Mergeada' ORDER BY id",
        &[],
    );
    let mut vistos = std::collections::BTreeSet::new();
    filas
        .into_iter()
        .filter(|f| vistos.insert(f.pedido.clone()))
        .map(|f| f.pedido)
        .collect()
}

/// Every escalation of the log, oldest first, paired with the first later act
/// that resolved it (the supervisor's `Approved`/`Devuelto`, or a
/// `Descartado`, `Mergeada` or `Cerrado` of the order). An unresolved
/// escalation keeps `resuelto` empty; a second escalation of the same order
/// is its own row.
pub fn escaladas(base: &Connection) -> Vec<Escalada> {
    let filas = event_rows(
        base,
        "SELECT pedido, tipo, datos, actor, ts FROM eventos \
         WHERE tipo IN ('Escalated','Approved','Devuelto','Descartado','Mergeada','Cerrado') \
         ORDER BY id",
        &[],
    );
    let mut abiertas: Vec<Escalada> = Vec::new();
    let mut cerradas: Vec<Escalada> = Vec::new();
    for EventRow {
        pedido,
        tipo,
        datos,
        ts,
        ..
    } in filas
    {
        if tipo == "Escalated" {
            abiertas.push(Escalada {
                pedido,
                escalado: ts,
                resuelto: None,
            });
            continue;
        }
        let resuelve = match tipo.as_str() {
            "Approved" => {
                datos["Approved"].get("source").and_then(Value::as_str) == Some("supervisor")
            }
            "Devuelto" => {
                datos["Devuelto"].get("cause").and_then(Value::as_str) == Some("supervisor")
            }
            _ => true,
        };
        if !resuelve {
            continue;
        }
        if let Some(i) = abiertas
            .iter()
            .position(|e| e.pedido == pedido && e.resuelto.is_none())
        {
            let mut e = abiertas.remove(i);
            e.resuelto = Some(ts);
            cerradas.push(e);
        }
    }
    cerradas.extend(abiertas);
    cerradas.sort_by(|a, b| a.escalado.cmp(&b.escalado));
    cerradas
}

#[cfg(test)]
mod finales_tests {
    use super::*;

    #[test]
    fn a_fallen_attempt_is_a_caido_receipt_without_a_commit() {
        for status in ["sin_entrega", "excepcion"] {
            assert!(is_fallen_attempt(&json!({"status": status})));
            assert!(is_fallen_attempt(
                &json!({"status": status, "commit": null})
            ));
            assert!(!is_fallen_attempt(
                &json!({"status": status, "commit": "039049d2b02d"})
            ));
        }
        for status in [
            "delivered",
            "closed",
            "superseded",
            "descartado",
            "blocked",
            "?",
        ] {
            assert!(!is_fallen_attempt(&json!({"status": status})), "{status}");
        }
        assert!(!is_fallen_attempt(&json!({})));
    }

    // VIGIA-SUPERVISOR: an escalation pairs with the act that resolved it,
    // never with an unrelated event, and a later escalation of the same
    // order is its own row.
    #[test]
    #[allow(clippy::unwrap_used)]
    fn escalations_pair_with_their_resolution() {
        let d = tempfile::tempdir().unwrap();
        let base = crate::conectar(&d.path().join("eventos.db")).unwrap();
        let filas = [
            (
                "P-1",
                "Escalated",
                r#"{"Escalated":{"class":"gate_red"}}"#,
                "2026-12-19T00:00:00Z",
            ),
            (
                "P-2",
                "Escalated",
                r#"{"Escalated":{"class":"gate_red"}}"#,
                "2026-12-19T00:10:00Z",
            ),
            (
                "P-1",
                "Approved",
                r#"{"Approved":{"head":"abc","source":"pm"}}"#,
                "2026-12-19T00:20:00Z",
            ),
            (
                "P-1",
                "Approved",
                r#"{"Approved":{"head":"abc","source":"supervisor"}}"#,
                "2026-12-19T00:30:00Z",
            ),
            (
                "P-3",
                "Escalated",
                r#"{"Escalated":{"class":"stuck"}}"#,
                "2026-12-19T00:40:00Z",
            ),
            (
                "P-3",
                "Escalated",
                r#"{"Escalated":{"class":"stuck"}}"#,
                "2026-12-19T00:50:00Z",
            ),
            (
                "P-3",
                "Descartado",
                r#"{"Descartado":{"motivo":"no"}}"#,
                "2026-12-19T01:00:00Z",
            ),
        ];
        for (n, (pedido, tipo, datos, ts)) in filas.into_iter().enumerate() {
            base.execute(
                "INSERT INTO eventos(pedido, tipo, datos, actor, ts, origen) \
                 VALUES(?1, ?2, ?3, 'test', ?4, ?5)",
                rusqlite::params![pedido, tipo, datos, ts, format!("origen-{n}")],
            )
            .unwrap();
        }
        let filas = escaladas(&base);
        assert_eq!(filas.len(), 4, "{filas:?}");
        assert_eq!(filas[0].pedido, "P-1");
        assert_eq!(filas[0].resuelto.as_deref(), Some("2026-12-19T00:30:00Z"));
        assert_eq!(filas[1].pedido, "P-2");
        assert_eq!(filas[1].resuelto, None);
        // P-3's first escalation takes the discard; the second stays open.
        assert_eq!(filas[2].pedido, "P-3");
        assert_eq!(filas[2].escalado, "2026-12-19T00:40:00Z");
        assert_eq!(filas[2].resuelto.as_deref(), Some("2026-12-19T01:00:00Z"));
        assert_eq!(filas[3].escalado, "2026-12-19T00:50:00Z");
        assert_eq!(filas[3].resuelto, None);
    }

    // REVISOR-CONFIANZA (c): a `Revisado` recorded before the confidence
    // field existed reads as `low`, with no blocking findings.
    #[test]
    fn an_old_revisado_without_confidence_reads_as_low() {
        use relay_core::evento::{Confidence, Evento};
        let viejo = serde_json::json!({"Revisado": {
            "pedido": "P-1", "head": "abc1234", "lente": "inverso",
            "veredicto": "ok", "n_hallazgos": 0,
            "actor": "revisor", "en": "2026-12-19T00:00:00Z",
        }});
        let Some(r) = Revision::de("P-1", &viejo, "2026-12-19T00:00:00Z") else {
            panic!("the old fact still reads");
        };
        assert_eq!(r.confidence, Confidence::Low);
        assert_eq!(r.n_blocking, 0);
        let Ok(Evento::Revisado {
            confidence,
            n_blocking,
            ..
        }) = serde_json::from_value::<Evento>(viejo)
        else {
            panic!("the old event still parses");
        };
        assert_eq!(Confidence::or_low(confidence), Confidence::Low);
        assert_eq!(n_blocking, 0);
    }

    // REVISORES-MEDIDOS: the metrics reader types every fact it needs, in
    // log order, with its actor and instant; other kinds never leak in.
    #[test]
    #[allow(clippy::unwrap_used)]
    fn review_facts_type_every_kind_in_log_order() {
        let d = tempfile::tempdir().unwrap();
        let base = crate::conectar(&d.path().join("eventos.db")).unwrap();
        let filas = [
            (
                "PrAbierta",
                r#"{"PrAbierta":{"head":"h1","pr":7}}"#,
                "registrar-pr",
            ),
            (
                "Revisado",
                r#"{"Revisado":{"head":"h1","lente":"inverso","veredicto":"devuelve","n_hallazgos":1}}"#,
                "revisor",
            ),
            (
                "RevisionCaida",
                r#"{"RevisionCaida":{"head":"h1","lente":"otra","motivo":"x"}}"#,
                "revisor",
            ),
            ("Devuelto", r#"{"Devuelto":{"motivo":"m"}}"#, "PM-x"),
            ("RevisionPm", r#"{"RevisionPm":{"head":"h1"}}"#, "PM-x"),
            (
                "GateTerminado",
                r#"{"GateTerminado":{"head":"h1","verde":false}}"#,
                "gate",
            ),
            ("Mergeada", r#"{"Mergeada":{}}"#, "motor"),
            ("Firmada", r#"{"Firmada":{"head":"h1"}}"#, "PO"),
            (
                "Approved",
                r#"{"Approved":{"head":"h2","source":"pm"}}"#,
                "PM-x",
            ),
            (
                "Approved",
                r#"{"Approved":{"head":"h2","source":"supervisor"}}"#,
                "PO",
            ),
        ];
        for (n, (tipo, datos, actor)) in filas.iter().enumerate() {
            base.execute(
                "INSERT INTO eventos(pedido, tipo, datos, actor, ts, origen) \
                 VALUES ('P-1', ?1, ?2, ?3, '2026-12-19T00:00:00Z', ?4)",
                rusqlite::params![tipo, datos, actor, format!("t#{n}")],
            )
            .unwrap();
        }
        let kinds: Vec<ReviewFactKind> = review_facts(&base).into_iter().map(|f| f.kind).collect();
        assert_eq!(kinds.len(), 8, "{kinds:?}");
        assert_eq!(kinds[0], ReviewFactKind::Head("h1".into()));
        assert!(
            matches!(&kinds[1], ReviewFactKind::Lens(r) if r.veredicto.as_deref() == Some("devuelve"))
        );
        assert!(matches!(&kinds[2], ReviewFactKind::Lens(r) if r.veredicto.is_none()));
        assert_eq!(kinds[3], ReviewFactKind::Returned);
        assert_eq!(kinds[4], ReviewFactKind::HumanOk("h1".into()));
        assert_eq!(
            kinds[5],
            ReviewFactKind::Gate {
                head: "h1".into(),
                green: false
            }
        );
        assert_eq!(kinds[6], ReviewFactKind::Merged);
        // EVENTO-APROBADA: the PM's `Approved` is its `ok`; a supervisor's is not.
        assert_eq!(kinds[7], ReviewFactKind::HumanOk("h2".into()));
        assert_eq!(review_facts(&base)[3].actor, "PM-x");
        assert_eq!(review_facts(&base)[7].actor, "PM-x");
    }

    #[test]
    fn finales_sql_names_every_spelling_es_final_accepts() {
        let sql = finales_sql();
        for e in [
            "superseded",
            "discarded",
            "closed",
            "descartado",
            "cerrado",
            "dropped",
        ] {
            assert!(es_final(e), "{e} es final");
            assert!(sql.contains(&format!("'{e}'")), "{e} en {sql}");
        }
        assert!(!sql.contains("'blocked'") && !sql.contains("'bloqueado'"));
        // `integrated`/`mergeado`/`integrado` leen `Mergeado`, que no es
        // terminal: el recibo fusionado aún converge a `Cerrado`.
        for e in ["integrated", "mergeado", "integrado"] {
            assert!(!es_final(e), "{e} no es final");
            assert!(!sql.contains(&format!("'{e}'")), "{e} fuera de {sql}");
        }
    }

    // PUNTO-UNICO-MERGE: every approval answers with its head and source;
    // a legacy row reads by its signer. `RevisionPm` is not an approval
    // (SU-9) and never appears.
    #[test]
    #[allow(clippy::unwrap_used)]
    fn approvals_carry_their_head_and_source() {
        use relay_core::evento::{Actor, ApprovalSource, Evento, Instante};
        use relay_core::ids::{PedidoId, Sha};
        let d = tempfile::tempdir().unwrap();
        let base = crate::conectar(&d.path().join("eventos.db")).unwrap();
        let pedido = |p: &str| PedidoId::nuevo(p).unwrap();
        let head = |h: &str| Sha::nuevo(h).unwrap();
        let actor = Actor::nuevo("test").unwrap();
        let en = Instante::nuevo("2026-12-19T00:00:00Z").unwrap();
        // The stored rows are whole events, the shape the writers leave.
        let filas = [
            Evento::Approved {
                pedido: pedido("P-1"),
                head: head("aaaaaaa"),
                source: ApprovalSource::Pm,
                actor: actor.clone(),
                en: en.clone(),
                harness: None,
                sesion: None,
                nota: None,
                sin_revisores: None,
            },
            Evento::Approved {
                pedido: pedido("P-1"),
                head: head("aaaaaaa"),
                source: ApprovalSource::Supervisor,
                actor: actor.clone(),
                en: en.clone(),
                harness: None,
                sesion: None,
                nota: None,
                sin_revisores: None,
            },
            Evento::Firmada {
                pedido: pedido("P-2"),
                head: head("bbbbbbb"),
                actor: actor.clone(),
                en: en.clone(),
                harness: Some("claude".to_string()),
                sesion: None,
                nota: None,
            },
            Evento::Firmada {
                pedido: pedido("P-2"),
                head: head("ccccccc"),
                actor: actor.clone(),
                en: en.clone(),
                harness: None,
                sesion: None,
                nota: None,
            },
            Evento::RevisionPm {
                pedido: pedido("P-3"),
                head: head("ddddddd"),
                actor,
                en,
            },
        ];
        for (n, evento) in filas.into_iter().enumerate() {
            base.execute(
                "INSERT INTO eventos(pedido, tipo, datos, actor, ts, origen) \
                 VALUES(?1, ?2, ?3, 'test', '2026-12-19T00:00:00Z', ?4)",
                rusqlite::params![
                    evento.pedido().as_str(),
                    evento.nombre(),
                    serde_json::to_string(&evento).unwrap(),
                    format!("origen-{n}")
                ],
            )
            .unwrap();
        }
        let vistas: Vec<(String, String, String)> = aprobaciones(&base)
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["pedido"].as_str().unwrap().to_string(),
                    r["head"].as_str().unwrap().to_string(),
                    r["source"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        assert_eq!(
            vistas,
            vec![
                ("P-1".into(), "aaaaaaa".into(), "pm".into()),
                ("P-1".into(), "aaaaaaa".into(), "supervisor".into()),
                ("P-2".into(), "bbbbbbb".into(), "supervisor".into()),
                ("P-2".into(), "ccccccc".into(), "pm".into()),
            ]
        );
    }
}

/// LANZAMIENTOS-UNA-LECTURA: inside one launches pass the readers share a
/// single reading per root, renewed after a write that changes it (a launch
/// receipt, an appended log line); outside the pass every call reads fresh.
#[cfg(test)]
mod launches_pass_tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn ids(root: &Path) -> Vec<String> {
        launches_at(root)
            .iter()
            .filter_map(|e| e.get("id").and_then(Value::as_str).map(str::to_string))
            .collect()
    }

    #[test]
    fn one_pass_reads_launches_once_and_a_write_renews() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        std::fs::create_dir_all(root.join(".lanzar")).unwrap();
        std::fs::write(
            root.join(".lanzar/log"),
            "{\"id\":\"LOG-1\",\"ticket\":\"T-1\"}\n",
        )
        .unwrap();
        let base = crate::conectar(&crate::ruta_db(root)).unwrap();
        base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(\
             'T-1--PM-a--1', ?1, 'h1', '.delivery', '2026-12-01T00:00:00Z')",
            rusqlite::params![
                r#"{"id":"T-1--PM-a--1","ticket":"T-1","session":"sess-1","status":"lanzado"}"#
            ],
        )
        .unwrap();
        drop(base);

        reset_launch_read_counts();
        // Outside a pass every call reads fresh, as before.
        assert_eq!(ids(root), ["LOG-1", "T-1--PM-a--1"]);
        assert_eq!(launch_read_count(root), 1);
        let _ = ids(root);
        assert_eq!(launch_read_count(root), 2, "outside a pass, no sharing");

        begin_launches_pass();
        assert_eq!(ids(root), ["LOG-1", "T-1--PM-a--1"]);
        let _ = ids(root);
        let _ = ids(root);
        assert_eq!(launch_read_count(root), 3, "one reading for the whole pass");

        // A launch inside the pass writes a receipt: the next reader sees
        // the new dev without waiting for the pass to end.
        let base = crate::conectar(&crate::ruta_db(root)).unwrap();
        base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(\
             'T-2--PM-a--1', ?1, 'h2', '.delivery', '2026-12-01T01:00:00Z')",
            rusqlite::params![
                r#"{"id":"T-2--PM-a--1","ticket":"T-2","session":"sess-2","status":"lanzado"}"#
            ],
        )
        .unwrap();
        drop(base);
        assert_eq!(ids(root), ["LOG-1", "T-1--PM-a--1", "T-2--PM-a--1"]);
        assert_eq!(launch_read_count(root), 4, "the launch renews the reading");
        let _ = ids(root);
        assert_eq!(launch_read_count(root), 4);

        // An appended frozen-log line renews it too.
        use std::io::Write;
        let mut log = std::fs::OpenOptions::new()
            .append(true)
            .open(root.join(".lanzar/log"))
            .unwrap();
        writeln!(log, "{{\"id\":\"LOG-2\",\"ticket\":\"T-3\"}}").unwrap();
        drop(log);
        assert!(ids(root).contains(&"LOG-2".to_string()), "{:?}", ids(root));
        assert_eq!(launch_read_count(root), 5);

        end_launches_pass();
        let _ = ids(root);
        assert_eq!(launch_read_count(root), 6, "after the pass, fresh again");
    }
}
