//! Consultas a la proyeccion de recibos (RUST-67).
//!
//! `core/records.py` (`pedidos_de_pr`, `vivos_en`), `core/lecturas.py`
//! (`indice_recibos_de`, `finales_recibos`) y `core/recibos_indice.py` releian
//! todos los recibos del `.lanzar` en cada pasada
//! (RECIBOS-SIN-BARRIDO-CUADRATICO). Estas tres consultas leen la tabla
//! `recibos` que mantiene `proyectar_recibo` y tocan como maximo O(resultado)
//! filas: cada una usa un indice de expresion (los crea el DDL de
//! `esquema.rs`) y los tests lo comprueban con `EXPLAIN QUERY PLAN`.
//!
//! Alcance (paridad con `core.records`, capturada antes de borrar el Python):
//! las tres miran solo el `.delivery` vigente (`sufijo = '.delivery'`, la
//! misma fuente que `records.recibos`) y excluyen los estados finales de
//! `records.FINAL` (`closed`, `descartado`, `superseded`, `dropped`).
//! Diferencia intencional: el archivo `archivo/**/*.delivery` no esta en la
//! base (el importador solo lee el `.lanzar` vivo), asi que un PR cuyo unico
//! recibo esta archivado no sale aqui; el puente de `pedidos_de_pr` lo
//! documenta y los llamadores vivos (registrar-pr, mergear) operan sobre PR
//! vigentes.
//!
//! `lector_recibos_de` (muerta, `MODULOS.md` 1.5) ni la segunda copia de
//! `parse_deuda` no se portan, segun el ticket.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use rusqlite::Connection;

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

/// Queue rows: `(id, suffix, data)` of the launch-queue suffixes, by id.
///
/// Parity with the queue files the engine walks (`.json`, `.json.claim`,
/// `.json.blocked`, `.json.discarded`): the single writer projects every
/// queue write, so these rows mirror those files. Readers enumerate the
/// files and resolve each entry through these rows; files without a row
/// (legacy) keep working until R4 cuts them.
pub fn queue(base: &Connection) -> Result<Vec<(String, String, serde_json::Value)>, Error> {
    let mut query = base.prepare(
        "SELECT id, sufijo, datos FROM recibos
         WHERE sufijo IN ('.json', '.json.claim', '.json.blocked', '.json.discarded')
         ORDER BY id",
    )?;
    let rows = query.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, suffix, data): (String, String, String) = row.map_err(Error::Sql)?;
        let data: serde_json::Value = serde_json::from_str(&data).map_err(|e| Error::Json {
            motivo: e.to_string(),
        })?;
        out.push((id, suffix, data));
    }
    Ok(out)
}

/// Delivery rows: `(id, data)` of the `.delivery` receipts in the table, by id.
///
/// Parity with the live plus archived `.delivery` files: archiving moves the
/// file, never the row, so archived receipts stay here. Readers enumerate
/// the files and resolve each id through these rows; files without a row
/// (legacy) keep working until R4 cuts them.
pub fn deliveries(base: &Connection) -> Result<Vec<(String, serde_json::Value)>, Error> {
    let mut query = base.prepare(
        "SELECT id, datos FROM recibos
         WHERE sufijo = ?1
         ORDER BY id",
    )?;
    let rows = query.query_map([SUFIJO_VIGENTE], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, data): (String, String) = row.map_err(Error::Sql)?;
        let data: serde_json::Value = serde_json::from_str(&data).map_err(|e| Error::Json {
            motivo: e.to_string(),
        })?;
        out.push((id, data));
    }
    Ok(out)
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

/// ¿Cuantos estados finales cubre la consulta? (los tests clavan la lista).
#[must_use]
pub fn finales() -> &'static [&'static str] {
    FINALES
}
