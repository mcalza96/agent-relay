//! Approved mockups (`maqueta.aprobada`): the owner's go-ahead on a
//! `maquetas/<file>.html` of the gestion.
//!
//! `relay maqueta aprobar <gestion> <archivo>` (run by the owner from his
//! own terminal; the shell guard blocks agent sessions, like `away on`)
//! records one append-only event here with the route and the file's
//! SHA-256 at approval time. Like the hand decisions in
//! [`crate::decision`], recording an approval inserts the event row only:
//! it does not touch the request projection or the `pedidos` table.
//! `pedido` carries the route relative to the gestion and `datos`
//! carries `{ruta, sha256}`. The launch check reads the latest event of
//! the route a ticket declares and refuses the launch when the file is
//! missing, was never approved, or no longer hashes to the approved
//! digest. A later approval supersedes an earlier one by construction.

use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::json;

use crate::{Error, Origen};

/// Event type of an approved mockup.
pub const MAQUETA_APROBADA: &str = "maqueta.aprobada";

/// Whether `ruta` is a mockup route of a gestion: relative, under
/// `maquetas/`, an `.html` file, with no empty, `.` or `..` component.
#[must_use]
pub fn ruta_valida(ruta: &str) -> bool {
    let Some(resto) = ruta.strip_prefix("maquetas/") else {
        return false;
    };
    !resto.is_empty()
        && ruta.ends_with(".html")
        && !ruta.contains('\\')
        && !ruta.chars().any(|c| c.is_whitespace() || c.is_control())
        && !resto
            .split('/')
            .any(|componente| componente.is_empty() || componente == "." || componente == "..")
}

/// The SHA-256 hex digest of `datos`: what an approval pins.
#[must_use]
pub fn sha256_hex(datos: &[u8]) -> String {
    use sha2::Digest;
    let mut digest = sha2::Sha256::new();
    digest.update(datos);
    digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Records one approval as a `maqueta.aprobada` event and returns the
/// event id. The caller owns the `origen` and the clock, like every
/// writer at the CLI edge.
pub fn registrar_aprobacion(
    base: &mut Connection,
    ruta: &str,
    sha256: &str,
    ts: &str,
    actor: &str,
    origen: impl Into<Origen>,
) -> Result<i64, Error> {
    let datos = json!({"ruta": ruta, "sha256": sha256}).to_string();
    let ts = crate::ts_utc(ts);
    let tx = base.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let origen = origen.into().resolver(&tx)?;
    tx.execute(
        "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
         VALUES(?1, NULL, ?2, ?3, ?4, ?5, ?6)",
        params![ruta, MAQUETA_APROBADA, datos, actor, ts, origen],
    )?;
    let id = tx.last_insert_rowid();
    tx.commit()?;
    Ok(id)
}

/// The SHA-256 of the latest approval of `ruta`, or `None` when the
/// route was never approved (or the latest event carries no digest).
#[must_use]
pub fn sha_aprobado(base: &Connection, ruta: &str) -> Option<String> {
    let mut consulta = base
        .prepare(
            "SELECT datos FROM eventos WHERE tipo = ?1 AND pedido = ?2 ORDER BY id DESC LIMIT 1",
        )
        .ok()?;
    let datos = consulta
        .query_row(params![MAQUETA_APROBADA, ruta], |fila| {
            fila.get::<_, String>(0)
        })
        .ok()?;
    let valor: serde_json::Value = serde_json::from_str(&datos).ok()?;
    valor
        .get("sha256")
        .and_then(serde_json::Value::as_str)
        .filter(|sha| !sha.is_empty())
        .map(str::to_string)
}
