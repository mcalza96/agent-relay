//! Consultas a la proyeccion de recibos (RUST-67).
//!
//! `core/records.py` (`pedidos_de_pr`, `vivos_en`), `core/lecturas.py`
//! (`indice_recibos_de`, `finales_recibos`) y `core/recibos_indice.py` releian
//! todos los recibos del `.lanzar` en cada pasada
//! (RECIBOS-SIN-BARRIDO-CUADRATICO). Estas consultas leen la tabla
//! `recibos` que mantiene `registrar_recibo` y tocan como maximo O(resultado)
//! filas: cada una usa un indice de expresion (los crea el DDL de
//! `esquema.rs`) y los tests lo comprueban con `EXPLAIN QUERY PLAN`.
//!
//! Scope (parity with `core.records`, captured before deleting the Python):
//! the delivery queries look only at the live `.delivery`
//! (`sufijo = '.delivery'`, the same source as `records.recibos`) and exclude
//! the final states of `records.FINAL` (`closed`, `descartado`, `superseded`,
//! `dropped`). Since FUENTE-UNICA-R1 the importer also upserts archived
//! `.delivery` files into the table (live files win on conflict, native
//! projections win over imports), so an archived-only receipt answers here;
//! archived files never emit events (the live file or the native projection
//! owns the chain).
//!
//! `cause_counts_by_day` (RELANZAR-MOTIVO) is not parity: it counts retired
//! receipts carrying a `causa` under any live suffix (`.delivery` and
//! `.json.discarded`).
//!
//! `lector_recibos_de` (muerta, `MODULOS.md` 1.5) ni la segunda copia de
//! `parse_deuda` no se portan, segun el ticket.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::Error;

/// Estados finales (`core.records.FINAL`): no cuentan como vivos.
///
/// Jarra legacy: los recibos viejos escriben `descartado`; los nuevos,
/// `discarded`. Ambas grafías cuentan; [`normalizar`] las unifica y los
/// lectores comparan la forma normalizada.
pub const FINALES: &[&str] = &["closed", "discarded", "superseded", "dropped"];

/// Vocabulario canónico de la máquina de pedidos (REQUEST-STATES-CLEAN).
///
/// Un solo lugar: los lectores normalizan contra [`normalizar`] y los
/// escritores nuevos solo emiten estas grafías. `queued`/`launching`/`launched`
/// nombran la cola y el arranque; `delivered`/`in_gate`/`blocked` la entrega;
/// `integrated`/`superseded`/`discarded`/`closed` son finales.
pub const ESTADOS: &[&str] = &[
    "queued",
    "launching",
    "launched",
    "delivered",
    "in_gate",
    "blocked",
    "integrated",
    "superseded",
    "discarded",
    "closed",
];

/// Estados finales en grafía canónica.
pub const FINALES_CANONICOS: &[&str] = &["closed", "discarded", "superseded"];

/// Una grafía vieja a la canónica (`descartado` → `discarded`,
/// `bloqueado` → `blocked`, `cerrado` → `closed`, `dropped` → `discarded`).
/// Lo desconocido pasa intacto: normalizar nunca inventa un estado.
#[must_use]
pub fn normalizar(estado: &str) -> &str {
    match estado {
        "descartado" | "discarded" => "discarded",
        "bloqueado" | "blocked" => "blocked",
        "cerrado" | "closed" => "closed",
        "dropped" => "discarded",
        otro => otro,
    }
}

/// ¿Estado final? Compara la forma normalizada: `descartado` y `discarded`
/// cuentan igual, sin listas gemelas en cada lector.
#[must_use]
pub fn es_final(estado: &str) -> bool {
    FINALES_CANONICOS.contains(&normalizar(estado))
}

/// Sufijo vigente: la misma fuente que `records.recibos` (solo `.delivery`).
const SUFIJO_VIGENTE: &str = ".delivery";

/// Ids de las entregas `delivered` que registran la PR `pr`.
///
/// Paridad: `[d["id"] for _, d, _ in recibos(root) if d["pr"] == pr and
/// d["status"] == "delivered"]`, ordenado por id.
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

/// Whether the order already carries a `Firmada` event at `head`
/// (FUENTE-UNICA-S6): signature ensures skip the orders the walk already
/// covers instead of stacking a redundant row.
pub fn firmada_cubre(base: &Connection, pedido: &str, head: &str) -> Result<bool, Error> {
    let n: i64 = base.query_row(
        "SELECT COUNT(*) FROM eventos
         WHERE tipo = 'Firmada' AND pedido = ?1
           AND json_extract(datos, '$.Firmada.head') = ?2",
        rusqlite::params![pedido, head],
        |fila| fila.get(0),
    )?;
    Ok(n > 0)
}

/// Ids con recibo vigente no final, ordenados.
///
/// Paridad: `[pid for pid, d, _ in recibos(root) if d["status"] not in
/// FINAL]`. La vida por cupo (`estado_pedido`, puerto, cola del gate) sigue
/// en Python hasta que el motor consuma esta consulta.
pub fn vivos(base: &Connection) -> Result<Vec<String>, Error> {
    let mut consulta = base.prepare(
        "SELECT id FROM recibos
         WHERE sufijo = ?1
           AND json_extract(datos, '$.status') NOT IN ('closed', 'cerrado', 'descartado', 'discarded', 'superseded', 'dropped')
         ORDER BY id",
    )?;
    let filas = consulta.query_map([SUFIJO_VIGENTE], |fila| fila.get(0))?;
    filas
        .collect::<Result<Vec<String>, _>>()
        .map_err(Error::Sql)
}

/// Vivos no finales agrupados por linea.
///
/// Paridad: los recibos no finales con `linea` (el `launch_records` con motor
/// sigue en `records.pedidos_vivos_por_linea`; esto es su mitad de recibos).
/// `BTreeMap` para un orden estable sin ordenar en cada llamador.
pub fn por_linea(base: &Connection) -> Result<BTreeMap<String, Vec<String>>, Error> {
    let mut consulta = base.prepare(
        "SELECT id, json_extract(datos, '$.linea') FROM recibos
         WHERE sufijo = ?1
           AND json_extract(datos, '$.status') NOT IN ('closed', 'cerrado', 'descartado', 'discarded', 'superseded', 'dropped')
           AND json_extract(datos, '$.linea') IS NOT NULL
         ORDER BY id",
    )?;
    let filas = consulta.query_map([SUFIJO_VIGENTE], |fila| {
        let id: String = fila.get(0)?;
        let linea: String = fila.get(1)?;
        Ok((linea, id))
    })?;
    let mut grupos: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for fila in filas {
        let (linea, id) = fila.map_err(Error::Sql)?;
        grupos.entry(linea).or_default().push(id);
    }
    Ok(grupos)
}

/// Causes per day over the projected receipts (RELANZAR-MOTIVO).
///
/// Day (`YYYY-MM-DD` of the receipt `ts`) to cause to retired-request count.
/// Only the closed [`crate::relaunch_cause::RELAUNCH_CAUSES`] list counts:
/// rows without a cause (or with anything else) never appear here. Both
/// superseded receipts (from `lanzar --retry`) and discarded ones (from
/// `descartar`) carry `causa`, so one relaunch counts once, on the day the
/// old request retired.
///
/// Reads the `recibos` projection (one row per live id), not the append-only
/// `eventos` log, so an idempotent rewrite of the same discard still counts
/// once.
pub fn cause_counts_by_day(
    base: &Connection,
) -> Result<BTreeMap<String, BTreeMap<String, i64>>, Error> {
    let mut consulta = base.prepare(
        "SELECT substr(ts, 1, 10), json_extract(datos, '$.causa'), COUNT(*) FROM recibos
          WHERE json_extract(datos, '$.causa') IN (?1, ?2, ?3, ?4, ?5)
          GROUP BY 1, 2 ORDER BY 1, 2",
    )?;
    let causas = crate::relaunch_cause::RELAUNCH_CAUSES;
    let filas = consulta.query_map(
        rusqlite::params![causas[0], causas[1], causas[2], causas[3], causas[4]],
        |fila| {
            let dia: String = fila.get(0)?;
            let causa: String = fila.get(1)?;
            let total: i64 = fila.get(2)?;
            Ok((dia, causa, total))
        },
    )?;
    let mut grupos: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
    for fila in filas {
        let (dia, causa, total) = fila.map_err(Error::Sql)?;
        grupos.entry(dia).or_default().insert(causa, total);
    }
    Ok(grupos)
}

/// `status` of the `recibos` table row for `id`, if any (C7: the table vote,
/// read straight from the table, never through the file fallback).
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

/// One queue-stage row of the `recibos` table (FUENTE-UNICA-R3): every
/// suffix except the current `.delivery`, so the engine reads the launch
/// queue from the table instead of walking `<inbox>/.lanzar/*.json*`.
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

/// Every `.delivery` row by id, ordered (FUENTE-UNICA-R3: the delivery
/// enumeration behind `resuelto_io::recibos_de` and the finished-dev pass,
/// moved here so no reader walks `archivo/` itself).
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

/// File suffix of the `recibos` row for `id`, if any (FUENTE-UNICA-R3: the
/// queue-stage readers judge the stage from the row, not from a file name).
pub fn row_suffix(base: &Connection, id: &str) -> Option<String> {
    let mut consulta = base
        .prepare("SELECT sufijo FROM recibos WHERE id = ?1")
        .ok()?;
    consulta.query_row([id], |fila| fila.get(0)).ok()
}

/// Next free `eventos.id` (FUENTE-UNICA-R5): writers number their `origen`
/// with it to keep the UNIQUE constraint, so the `MAX(id)` stays in this
/// crate instead of one SQL copy per writer.
pub fn next_event_id(base: &Connection) -> Result<i64, Error> {
    Ok(
        base.query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM eventos", [], |fila| {
            fila.get(0)
        })?,
    )
}

/// Projection timestamp (`ts` column) of the `recibos` row for `id`, if any
/// (FUENTE-UNICA-R3: the stuck clock of a receipt whose file is gone).
pub fn row_ts(base: &Connection, id: &str) -> Option<String> {
    let mut consulta = base.prepare("SELECT ts FROM recibos WHERE id = ?1").ok()?;
    consulta.query_row([id], |fila| fila.get(0)).ok()
}

/// Every receipt id in the table, ordered. Replaces the reader-side
/// directory walk that enumerated `.delivery` files: readers take their id
/// set from here (FUENTE-UNICA-R1: no traversal outside relay-log).
pub fn ids_recibos(base: &Connection) -> Result<Vec<String>, Error> {
    let mut consulta = base.prepare("SELECT id FROM recibos ORDER BY id")?;
    let filas = consulta.query_map([], |fila| fila.get(0))?;
    filas
        .collect::<Result<Vec<String>, _>>()
        .map_err(Error::Sql)
}

/// Every pedido with at least one event, ordered. Lives here (not in the
/// CLI oracle) so no SQL stays outside relay-log (FUENTE-UNICA-R1).
pub fn ids_eventos(base: &Connection) -> Result<Vec<String>, Error> {
    let mut consulta = base.prepare("SELECT DISTINCT pedido FROM eventos ORDER BY pedido")?;
    let filas = consulta.query_map([], |fila| fila.get(0))?;
    filas
        .collect::<Result<Vec<String>, _>>()
        .map_err(Error::Sql)
}

/// One `.delivery` row of a line: callers filter final states in Rust, like
/// the file walk did, and rank recency by `ts` (projection time for native
/// rows, file mtime for imported ones, both `YYYY-MM-DDTHH:MM:SSZ`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReciboLinea {
    /// Receipt id (table key).
    pub id: String,
    /// Stored receipt document (raw file text for imported rows).
    pub datos: Value,
    /// Row timestamp, lexicographically ordered.
    pub ts: String,
}

/// Every `.delivery` row carrying `linea`, oldest first (ties by id).
/// Final-state filtering stays with the caller: `pendientes` keeps the
/// non-final ones, `pr_abierta_de_linea` ranks all of them by `(ts, pr)`.
pub fn recibos_de_linea(base: &Connection, linea: &str) -> Result<Vec<ReciboLinea>, Error> {
    let mut consulta = base.prepare(
        "SELECT id, datos, ts FROM recibos
          WHERE sufijo = ?1
            AND json_extract(datos, '$.linea') = ?2
          ORDER BY ts, id",
    )?;
    let filas = consulta.query_map(rusqlite::params![SUFIJO_VIGENTE, linea], |fila| {
        let id: String = fila.get(0)?;
        let texto: String = fila.get(1)?;
        let ts: String = fila.get(2)?;
        let datos: Value = serde_json::from_str(&texto).map_err(|_| {
            rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                "recibo no es JSON".into(),
            )
        })?;
        Ok(ReciboLinea { id, datos, ts })
    })?;
    filas.collect::<Result<Vec<_>, _>>().map_err(Error::Sql)
}

/// Every gate result row (FUENTE-UNICA-S5), oldest first: the `datos` of
/// each `gate.finished` event, in arrival order. This is the single read
/// door that replaced the `gates.jsonl` walk; the retention criterion is
/// [`gate_rows_since`], applied by the readers that need a window.
pub fn gate_rows(base: &Connection) -> Result<Vec<Value>, Error> {
    gate_rows_filtered(base, None)
}

/// Gate rows whose run start (`inicio`, the event `ts`) is at or after
/// `desde` (ISO text, lexicographic): the retention window over events
/// that replaces pruning the live book into a second archive file.
pub fn gate_rows_since(base: &Connection, desde: &str) -> Result<Vec<Value>, Error> {
    gate_rows_filtered(base, Some(desde))
}

fn gate_row(fila: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let texto: String = fila.get(0)?;
    serde_json::from_str::<Value>(&texto).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            "gate event datos is not JSON".into(),
        )
    })
}

fn gate_rows_filtered(base: &Connection, desde: Option<&str>) -> Result<Vec<Value>, Error> {
    match desde {
        Some(desde) => {
            let mut consulta =
                base.prepare("SELECT datos FROM eventos WHERE tipo = ?1 AND ts >= ?2 ORDER BY id")?;
            let filas =
                consulta.query_map(rusqlite::params![crate::gate::TIPO, desde], gate_row)?;
            filas.collect::<Result<Vec<_>, _>>().map_err(Error::Sql)
        }
        None => {
            let mut consulta =
                base.prepare("SELECT datos FROM eventos WHERE tipo = ?1 ORDER BY id")?;
            let filas = consulta.query_map([crate::gate::TIPO], gate_row)?;
            filas.collect::<Result<Vec<_>, _>>().map_err(Error::Sql)
        }
    }
}

/// ¿Cuantos estados finales cubre la consulta? (los tests clavan la lista).
#[must_use]
pub fn finales() -> &'static [&'static str] {
    FINALES
}

// DB-CONSULTAS-B: consultas con nombre para `relay db` (una sentencia
// indexada con `LIMIT ?`; `pendientes_de` la usará turn-end: vive aquí).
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

/// Línea del pedido: eventos por `ts`, estado de la proyección y recibo.
pub fn linea_pedido(base: &Connection, pedido: &str, limite: i64) -> Result<Value, Error> {
    let eventos = todas(
        base,
        "SELECT id, pedido, ticket, intento, tipo, pr, actor, ts, origen
         FROM v_pedido WHERE pedido = ?1 ORDER BY ts LIMIT ?2",
        rusqlite::params![pedido, limite],
    )?;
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
        "SELECT pedido, pr, estado FROM v_ticket WHERE ticket = ?1 ORDER BY ts LIMIT ?2",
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

/// La PR: pedidos y firmas (`Firmada`).
pub fn resumen_pr(base: &Connection, pr: i64, limite: i64) -> Result<Value, Error> {
    let filas = todas(
        base,
        "SELECT pedido, tipo, actor, ts, origen
         FROM v_pr WHERE pr = ?1 ORDER BY ts LIMIT ?2",
        rusqlite::params![pr, limite],
    )?;
    let mut pedidos: Vec<String> = Vec::new();
    let mut firmas: Vec<Value> = Vec::new();
    for fila in &filas {
        // Gate facts carry `pr` in their row but are not requests of the PR
        // (FUENTE-UNICA-S5): the PR summary lists orders, not gate keys.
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
        if fila.get("tipo").and_then(Value::as_str) == Some("Firmada") {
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
/// plus `harness`/`sesion`/`nota` when recorded).
///
/// FUENTE-UNICA-S6: replaces the `.sesiones/aprobaciones.jsonl` walk. The
/// PR comes from the receipt of the signed order — native `Firmada` events
/// carry no PR (their generated `pr` column is NULL) — so a signature whose
/// receipt is gone answers without `pr`, like an unmapped legacy row.
pub fn firmas(base: &Connection) -> Result<Vec<Value>, Error> {
    let mut consulta = base.prepare(
        "SELECT e.pedido, e.actor, e.ts,
                json_extract(e.datos, '$.Firmada.head'),
                json_extract(e.datos, '$.Firmada.harness'),
                json_extract(e.datos, '$.Firmada.sesion'),
                json_extract(e.datos, '$.Firmada.nota'),
                json_extract(r.datos, '$.pr')
         FROM eventos e LEFT JOIN recibos r ON r.id = e.pedido
         WHERE e.tipo = 'Firmada' ORDER BY e.ts, e.id",
    )?;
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
    filas.collect::<Result<Vec<_>, _>>().map_err(Error::Sql)
}

/// Signatures of PR `pr`, oldest first.
pub fn firmas_de_pr(base: &Connection, pr: i64) -> Result<Vec<Value>, Error> {
    Ok(firmas(base)?
        .into_iter()
        .filter(|f| f.get("pr").and_then(Value::as_i64) == Some(pr))
        .collect())
}

/// Session registry rows as legacy-shaped objects
/// (`sesion`, `rol`, `hash`, `buzon`, `harness`).
///
/// FUENTE-UNICA-S6: replaces the `.sesiones/registro.jsonl` walk.
pub fn sesiones(base: &Connection) -> Result<Vec<Value>, Error> {
    let mut consulta = base.prepare(
        "SELECT sesion, rol, hash, buzon, harness FROM sesiones ORDER BY rowid",
    )?;
    let filas = consulta.query_map([], |fila| {
        let sesion: String = fila.get(0)?;
        let rol: String = fila.get(1)?;
        let hash: Option<String> = fila.get(2)?;
        let buzon: Option<String> = fila.get(3)?;
        let harness: Option<String> = fila.get(4)?;
        Ok(json!({
            "sesion": sesion, "rol": rol, "hash": hash,
            "buzon": buzon, "harness": harness,
        }))
    })?;
    filas.collect::<Result<Vec<_>, _>>().map_err(Error::Sql)
}

/// Launch records: receipts carrying a `session`, oldest first.
///
/// FUENTE-UNICA-S6: replaces the `.lanzar/log` walks (`cuota::registros`,
/// `proyeccion::recibos::leer_registro`, `reunir::leer_lanzamientos`). The
/// receipt carries the launch fields the log row held (`registrar` copies
/// them over), so the table row answers the same keys.
pub fn lanzamientos(base: &Connection) -> Result<Vec<Value>, Error> {
    let mut consulta = base.prepare(
        "SELECT datos FROM recibos
         WHERE json_extract(datos, '$.session') IS NOT NULL
         ORDER BY ts, id",
    )?;
    let textos: Vec<String> = consulta
        .query_map([], |fila| fila.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    textos
        .iter()
        .map(|t| {
            serde_json::from_str::<Value>(t).map_err(|e| Error::Json {
                motivo: format!("launch record is not JSON: {e}"),
            })
        })
        .collect()
}

/// One JSON object per line of a frozen JSONL file; broken lines are
/// skipped, like every legacy file reader.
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

/// Launch records as the readers knew them (FUENTE-UNICA-S6): the `recibos`
/// rows carrying a `session` overlaid on the frozen `.lanzar/log` lines,
/// joined by request id, the table winning per key.
///
/// A writer-created base holds only the rows it projected, so file-only
/// records would vanish under table-wins-when-nonempty (a discard would
/// orphan a live line-mate, a re-delivery would miss the launch fields the
/// delivery receipt never copied). The frozen log line stays the authority
/// for the static launch fields; the table row owns the live receipt state.
/// Order: log order (duplicates kept, so a doubled launch still errors),
/// then table-only rows in table order.
#[must_use]
pub fn lanzamientos_todos(base: Option<&Connection>, raiz: &Path) -> Vec<Value> {
    let tabla: BTreeMap<String, Value> = base
        .and_then(|b| lanzamientos(b).ok())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|fila| {
            let id = fila
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_string);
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
            if let (Some(destino), Some(origen)) =
                (mezcla.as_object_mut(), fila.as_object())
            {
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
    if let Some(b) = base {
        if let Ok(filas) = lanzamientos(b) {
            for fila in filas {
                let id = fila.get("id").and_then(Value::as_str).unwrap_or("");
                if !vistos.contains(id) {
                    if !id.is_empty() {
                        vistos.insert(id.to_string());
                    }
                    out.push(fila);
                }
            }
        }
    }
    out
}

/// Signature rows as the readers knew them (FUENTE-UNICA-S6): the `Firmada`
/// events plus the frozen `.sesiones/aprobaciones.jsonl` rows, deduped by
/// (pr, head, signer), the event winning. The importer backfills every file
/// key into the event, so the event row is a superset and no merge is
/// needed — unlike the launch records, whose receipts never copied every
/// log key.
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

/// Session-registry rows as the readers knew them (FUENTE-UNICA-S6): the
/// `sesiones` table plus the frozen `.sesiones/registro.jsonl` rows,
/// deduped by (session, role), the table row winning. The importer
/// backfills every file key, so no merge is needed.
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
