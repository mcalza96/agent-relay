//! Escritor unico: `registrar` y el latido reservado del check.
//!
//! `registrar` abre `BEGIN IMMEDIATE`, lee la proyeccion, valida `--esperado`
//! y aplica la tabla pura. Ante rechazo (o foto vieja) devuelve el error sin
//! commitear: la transaccion cae y no queda ninguna fila nueva.

use relay_core::efecto::Efecto;
use relay_core::estado::Pedido;
use relay_core::evento::Evento;
use relay_core::transicion::Transicion;
use rusqlite::{params, Connection, TransactionBehavior};
use std::path::{Path, PathBuf};

use crate::{es_reservado, proyeccion, Error, TIPO_LATIDO_CHECK};

/// Cuerpo del evento (bajo el tag externo del enum) para leer un campo.
fn cuerpo(plano: &serde_json::Value) -> Result<&serde_json::Value, Error> {
    plano
        .as_object()
        .and_then(|obj| obj.values().next())
        .ok_or_else(|| Error::Json {
            motivo: "el evento no trae cuerpo".to_string(),
        })
}

/// Campo de texto obligatorio del evento serializado (actor, en, ...).
/// Campo de texto obligatorio del cuerpo del evento (actor, en, ...).
fn campo_texto(cuerpo: &serde_json::Value, campo: &str) -> Result<String, Error> {
    cuerpo
        .get(campo)
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| Error::Json {
            motivo: format!("el evento no trae {campo}"),
        })
}

/// Raiz de inbox deducida de la ruta real de la base (`<raiz>/.relay/eventos.db`).
/// Sin `std::env`: la base sabe donde esta, sin reloj ni entorno globales.
fn raiz_en_base(base: &Connection) -> Option<PathBuf> {
    let archivo: String = base
        .query_row("PRAGMA database_list", [], |fila| fila.get(2))
        .ok()?;
    let archivo = Path::new(&archivo);
    archivo.parent()?.parent().map(Path::to_path_buf)
}

/// Con `eventos` vacia, trae primero el estado legacy (RUST-21).
fn auto_importar(base: &mut Connection) -> Result<(), Error> {
    let total: i64 = base.query_row("SELECT COUNT(*) FROM eventos", [], |fila| fila.get(0))?;
    if total == 0 {
        if let Some(raiz) = raiz_en_base(base) {
            crate::importar::importar(base, &raiz)?;
        }
    }
    Ok(())
}

/// Persists one applied transition inside the caller's transaction: event
/// row, projection, notices to `outbox` and opened obligations. Shared by
/// `registrar` and the typed cohort of `proyectar_recibo` (EVENTOS-T1).
pub(crate) fn escribir(
    tx: &rusqlite::Transaction<'_>,
    evento: &Evento,
    transicion: &Transicion,
    origen: &str,
) -> Result<(), Error> {
    let plano = serde_json::to_value(evento).map_err(|e| Error::Json {
        motivo: e.to_string(),
    })?;
    let dentro = cuerpo(&plano)?.clone();
    let actor = campo_texto(&dentro, "actor")?;
    let ts = campo_texto(&dentro, "en")?;
    let intento = dentro
        .get("intento")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let datos = serde_json::to_string(evento).map_err(|e| Error::Json {
        motivo: e.to_string(),
    })?;
    tx.execute(
        "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            evento.pedido().as_str(),
            intento,
            evento.nombre(),
            datos,
            actor,
            ts,
            origen,
        ],
    )?;
    proyeccion::guardar(tx, transicion.nuevo_pedido(), &ts)?;
    for efecto in transicion.efectos() {
        match efecto {
            Efecto::Avisar {
                destinatario,
                clave,
            } => {
                let cuerpo = serde_json::to_string(&serde_json::json!({
                    "pedido": evento.pedido().as_str(),
                    "tipo": evento.nombre(),
                    "destinatario": destinatario,
                }))
                .map_err(|e| Error::Json {
                    motivo: e.to_string(),
                })?;
                tx.execute(
                    "INSERT OR IGNORE INTO outbox(clave, destinatario, cuerpo, entregado_ts)
                     VALUES(?1, ?2, ?3, NULL)",
                    params![clave, destinatario, cuerpo],
                )?;
            }
            Efecto::Obligacion { dueno, vence } => {
                // Each nominal opens at most once per order: the state table
                // only emits it on entry, so the first opening stands.
                tx.execute(
                    "INSERT OR IGNORE INTO obligaciones(pedido, dueno, nominal, abierta_ts)
                     VALUES(?1, ?2, ?3, ?4)",
                    params![evento.pedido().as_str(), dueno, vence, ts],
                )?;
            }
            Efecto::PublicarEstado { head, verde } => {
                // The engine publishes it on GitHub; one row per (order, head, verdict).
                let cuerpo = serde_json::json!({
                    "pedido": evento.pedido().as_str(),
                    "tipo": "PublicarEstado",
                    "head": head.as_str(),
                    "verde": verde,
                })
                .to_string();
                let clave = format!(
                    "{}:gate:{}:{verde}",
                    evento.pedido().as_str(),
                    head.as_str()
                );
                tx.execute(
                    "INSERT OR IGNORE INTO outbox(clave, destinatario, cuerpo, entregado_ts)
                     VALUES(?1, ?2, ?3, NULL)",
                    params![clave, relay_core::efecto::DESTINO_GITHUB, cuerpo],
                )?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Registra el evento: aplica la tabla y persiste evento + proyeccion +
/// avisos en una sola transaccion. Devuelve la transicion aplicada.
pub fn registrar(
    base: &mut Connection,
    evento: &Evento,
    origen: &str,
    esperado: Option<&Pedido>,
) -> Result<Transicion, Error> {
    if es_reservado(evento.nombre()) {
        return Err(Error::TipoReservado(evento.nombre().to_string()));
    }
    auto_importar(base)?;
    let tx = base.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let vigente = match proyeccion::leer(&tx, evento.pedido())? {
        Some(pedido) => pedido,
        None => {
            return Err(Error::SinBase(format!(
                "pedido {} sin proyección: el primer evento debe ser Lanzado",
                evento.pedido()
            )));
        }
    };
    if let Some(foto) = esperado {
        if foto != &vigente {
            return Err(Error::ReciboCambiado);
        }
    }
    // Pura: si rechaza, se devuelve el error y la `tx` cae sin commitear.
    let transicion = relay_core::aplicar(&vigente, evento)?;
    escribir(&tx, evento, &transicion, origen)?;
    tx.commit()?;
    Ok(transicion)
}

/// Latido del check (M-26/M-95): entra con el tipo reservado, sin pasar por
/// la tabla ni tocar la proyeccion. El check nunca depende de las vueltas
/// del fondo; RUST-22 consume este evento.
pub fn registrar_latido(
    base: &mut Connection,
    alcance: &str,
    actor: &str,
    ts: &str,
    origen: &str,
) -> Result<i64, Error> {
    let tx = base.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
         VALUES(?1, NULL, ?2, '{}', ?3, ?4, ?5)",
        params![alcance, TIPO_LATIDO_CHECK, actor, ts, origen],
    )?;
    let id = tx.last_insert_rowid();
    tx.commit()?;
    Ok(id)
}
