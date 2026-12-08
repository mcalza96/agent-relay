//! Mandates (MANDATE-CORE, `epic-rust/PROPUESTA-MANDATO.md`).
//!
//! A mandate is the owner's (or the PO's) standing order, kept as facts in
//! the event log instead of in a session's memory. It lives in the same
//! `eventos` table under its own id (`MD-N`) and its own types, outside the
//! request state table: `registrar` never sees them, like the check beat.
//!
//! - `mandate.opened`: the order, literal, with scope, deadline and grants.
//! - `mandate.closed`: deadline, done, owner or superseded.
//! - `mandate.nudged`: a stop hook handed the next work back to the agent;
//!   the fingerprint of that list lets the caller see a stuck loop.
//!
//! One live mandate per addressee: opening a new one supersedes the old one
//! in the same transaction.

use rusqlite::{params, Connection, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::Error;

/// Event type of an opened mandate.
pub const ABIERTO: &str = "mandate.opened";
/// Event type of a closed mandate.
pub const CERRADO: &str = "mandate.closed";
/// Event type of a nudge from a stop hook.
pub const EMPUJE: &str = "mandate.nudged";

/// What a mandate covers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alcance {
    /// Epic directory under the gestion (`epic-rust`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epic: Option<String>,
    /// Explicit tickets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tickets: Vec<String>,
}

/// A standing order, as opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mandato {
    /// `MD-N`, assigned on open.
    pub id: String,
    /// Who gave it (`owner`, `claude`, `PM-x`).
    pub by: String,
    /// Addressee: a mailbox (`claude`, `PM-rust`) or an attempt id.
    pub to: String,
    /// The order, word for word.
    pub words: String,
    /// What it covers.
    #[serde(default)]
    pub scope: Alcance,
    /// Deadline as UTC `YYYY-MM-DDTHH:MM:SSZ`; `None` until closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    /// Permissions the order enables (`away-merge`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grants: Vec<String>,
    /// When it was opened (UTC).
    pub opened: String,
}

impl Mandato {
    /// Live at `ahora` (same UTC format): not past its deadline.
    #[must_use]
    pub fn vigente_en(&self, ahora: &str) -> bool {
        self.until.as_deref().is_none_or(|fin| ahora < fin)
    }
}

fn json<T: Serialize>(valor: &T) -> Result<String, Error> {
    serde_json::to_string(valor).map_err(|e| Error::Json {
        motivo: e.to_string(),
    })
}

fn insertar(
    tx: &Connection,
    id: &str,
    tipo: &str,
    datos: &str,
    actor: &str,
    ts: &str,
) -> Result<(), Error> {
    let n: i64 = tx.query_row(
        "SELECT COUNT(*) FROM eventos WHERE pedido = ?1",
        [id],
        |f| f.get(0),
    )?;
    tx.execute(
        "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
         VALUES(?1, NULL, ?2, ?3, ?4, ?5, ?6)",
        params![id, tipo, datos, actor, ts, format!("{id}:{n}:{tipo}")],
    )?;
    Ok(())
}

/// Every mandate never closed, oldest first (deadline not applied).
fn abiertos(base: &Connection) -> Result<Vec<Mandato>, Error> {
    let mut consulta = base.prepare(
        "SELECT datos FROM eventos WHERE tipo = ?1 AND pedido NOT IN
           (SELECT pedido FROM eventos WHERE tipo = ?2) ORDER BY id",
    )?;
    let filas = consulta.query_map(params![ABIERTO, CERRADO], |f| f.get::<_, String>(0))?;
    let mut lista = Vec::new();
    for fila in filas {
        let texto = fila?;
        lista.push(serde_json::from_str(&texto).map_err(|e| Error::Json {
            motivo: e.to_string(),
        })?);
    }
    Ok(lista)
}

/// Opens a mandate; supersedes the addressee's live one. Returns it with its id.
pub fn abrir(base: &mut Connection, mut nuevo: Mandato) -> Result<Mandato, Error> {
    let tx = base.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let previos: i64 = tx.query_row(
        "SELECT COUNT(DISTINCT pedido) FROM eventos WHERE tipo = ?1",
        [ABIERTO],
        |f| f.get(0),
    )?;
    nuevo.id = format!("MD-{}", previos + 1);
    for viejo in abiertos(&tx)?.into_iter().filter(|m| m.to == nuevo.to) {
        let datos = json(&serde_json::json!({"reason": "superseded", "by": nuevo.id}))?;
        insertar(&tx, &viejo.id, CERRADO, &datos, &nuevo.by, &nuevo.opened)?;
    }
    insertar(
        &tx,
        &nuevo.id,
        ABIERTO,
        &json(&nuevo)?,
        &nuevo.by,
        &nuevo.opened,
    )?;
    tx.commit()?;
    Ok(nuevo)
}

/// Closes a mandate; `false` when it was not open.
pub fn cerrar(
    base: &mut Connection,
    id: &str,
    motivo: &str,
    por: &str,
    ts: &str,
) -> Result<bool, Error> {
    let tx = base.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !abiertos(&tx)?.iter().any(|m| m.id == id) {
        return Ok(false);
    }
    insertar(
        &tx,
        id,
        CERRADO,
        &json(&serde_json::json!({"reason": motivo}))?,
        por,
        ts,
    )?;
    tx.commit()?;
    Ok(true)
}

/// The addressee's live mandate at `ahora`, if any.
pub fn vigente(base: &Connection, para: &str, ahora: &str) -> Result<Option<Mandato>, Error> {
    Ok(abiertos(base)?
        .into_iter()
        .rev()
        .find(|m| m.to == para && m.vigente_en(ahora)))
}

/// Every live mandate at `ahora`.
pub fn vigentes(base: &Connection, ahora: &str) -> Result<Vec<Mandato>, Error> {
    Ok(abiertos(base)?
        .into_iter()
        .filter(|m| m.vigente_en(ahora))
        .collect())
}

/// Records a nudge with the fingerprint of the work handed back; returns
/// how many nudges in a row (this one included) carried that same fingerprint.
pub fn empujar(base: &mut Connection, id: &str, huella: &str, ts: &str) -> Result<usize, Error> {
    let tx = base.transaction_with_behavior(TransactionBehavior::Immediate)?;
    insertar(
        &tx,
        id,
        EMPUJE,
        &json(&serde_json::json!({"fingerprint": huella}))?,
        "turn-end",
        ts,
    )?;
    let mut consulta =
        tx.prepare("SELECT datos FROM eventos WHERE pedido = ?1 AND tipo = ?2 ORDER BY id DESC")?;
    let huellas = consulta.query_map(params![id, EMPUJE], |f| f.get::<_, String>(0))?;
    let seguidos = contar_seguidos(huellas, huella)?;
    drop(consulta);
    tx.commit()?;
    Ok(seguidos)
}

/// Consecutive nudges already recorded with this fingerprint (this one not
/// included): the read-only half of [`empujar`]. A dry consult uses it so
/// asking what would be pushed never spends the cap.
pub fn seguidos(base: &Connection, id: &str, huella: &str) -> Result<usize, Error> {
    let mut consulta =
        base.prepare("SELECT datos FROM eventos WHERE pedido = ?1 AND tipo = ?2 ORDER BY id DESC")?;
    let huellas = consulta.query_map(params![id, EMPUJE], |f| f.get::<_, String>(0))?;
    contar_seguidos(huellas, huella)
}

/// Counts the leading run of rows carrying `huella`, newest first.
fn contar_seguidos(
    filas: impl Iterator<Item = Result<String, rusqlite::Error>>,
    huella: &str,
) -> Result<usize, Error> {
    let mut seguidos = 0;
    for datos in filas {
        let valor: serde_json::Value = serde_json::from_str(&datos?).unwrap_or_default();
        if valor.get("fingerprint").and_then(|v| v.as_str()) != Some(huella) {
            break;
        }
        seguidos += 1;
    }
    Ok(seguidos)
}
