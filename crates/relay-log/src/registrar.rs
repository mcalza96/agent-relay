//! Escritor unico: `registrar` y el latido reservado del check.
//!
//! `registrar` abre `BEGIN IMMEDIATE`, lee la proyeccion, valida `--esperado`
//! y aplica la tabla pura. Ante rechazo (o foto vieja) devuelve el error sin
//! commitear: la transaccion cae y no queda ninguna fila nueva.

use relay_core::efecto::Efecto;
use relay_core::estado::{Estado, Pedido};
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::PedidoId;
use relay_core::transicion::Transicion;
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

use crate::importar::{pr_de, sha_de};
use crate::proyectar_recibo::{estado_legacy, fila_cruda, huella, ruta_recibo, sufijo, SUFIJOS};
use crate::{derivar, es_reservado, proyeccion, Error, TIPO_LATIDO_CHECK};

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
/// row, projection and notices to `outbox`. Shared by `registrar` and
/// `registrar_recibo`.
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

/// Target state of a receipt document, refined with the PR fields the
/// receipt carries (an `en_gate`/`verified` receipt with `pr` stands for
/// `PrAbierta`; `registrado`/`firmado` take `pr`/`head` from the document).
fn destino_refinado(datos: &Value) -> Result<Estado, Error> {
    let legado = crate::proyectar_recibo::destino(datos)?;
    let pr = pr_de(datos);
    if matches!(legado, Estado::Entregado | Estado::EnRevision) && pr.is_some() {
        return Ok(Estado::PrAbierta {
            pr,
            head: sha_de(datos, &["pr_head", "commit"]),
        });
    }
    Ok(match legado {
        Estado::PrAbierta { .. } => Estado::PrAbierta {
            pr,
            head: sha_de(datos, &["pr_head", "commit"]),
        },
        Estado::Firmada { .. } => Estado::Firmada {
            head: sha_de(datos, &["pr_head", "commit", "base"]),
        },
        otro => otro,
    })
}

/// Writes a receipt as typed domain events plus its `recibos` projection,
/// in one transaction (CONS-MAQUINA). The receipt document is merged over
/// the stored row when it carries no `_ruta` (stub gate: a partial payload
/// never wipes the launch identity), the target state is derived, and the
/// shortest typed walk from the stored projection is applied event by
/// event: any rejection (or no walk) fails the whole write and leaves no
/// row behind. The non-state fields (sha, report, `gate_pedido`, pr, head)
/// ride as the events' fields and land in the projected row in the same
/// transaction. A payload that keeps the current state writes only the row.
/// Returns the receipt document as projected.
#[allow(clippy::too_many_lines)]
pub fn registrar_recibo(
    base: &mut Connection,
    raiz: &Path,
    id: &PedidoId,
    datos: &Value,
    ts: &str,
    actor: &str,
    origen: &str,
) -> Result<Value, Error> {
    let previa = if datos.get("_ruta").is_none() {
        fila_cruda(base, id)?
    } else {
        None
    };
    let (efectivo, ruta_previa) = match (&previa, datos.as_object()) {
        (Some((texto_previo, sufijo_previo)), Some(campos)) => {
            let guardado: Value = serde_json::from_str(texto_previo).map_err(|e| Error::Json {
                motivo: e.to_string(),
            })?;
            let mut fusion = guardado.as_object().cloned().unwrap_or_default();
            for (clave, valor) in campos {
                fusion.insert(clave.clone(), valor.clone());
            }
            let fusion = Value::Object(fusion);
            let ruta = if SUFIJOS.contains(&sufijo_previo.as_str()) {
                ruta_recibo(raiz, id.as_str(), sufijo_previo)
            } else {
                ruta_recibo(raiz, id.as_str(), sufijo(&destino_refinado(&fusion)?))
            };
            (fusion, Some(ruta))
        }
        _ => (datos.clone(), None),
    };
    let datos = &efectivo;
    let destino = destino_refinado(datos)?;
    // The caller's route (when resolved) still decides the stored suffix,
    // although no compat file is written (FUENTE-UNICA-R4).
    let ruta = ruta_previa.unwrap_or_else(|| {
        datos
            .get("_ruta")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| ruta_recibo(raiz, id.as_str(), sufijo(&destino)))
    });
    let extension = SUFIJOS
        .iter()
        .find(|s| ruta.to_string_lossy().ends_with(**s))
        .copied()
        .unwrap_or_else(|| sufijo(&destino));
    let mut recibo: Map<String, Value> = datos.as_object().cloned().unwrap_or_default();
    recibo.retain(|clave, _| !clave.starts_with('_'));
    recibo.insert("id".to_string(), Value::String(id.as_str().to_string()));
    let status = datos
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or_else(|| estado_legacy(&destino));
    recibo.insert("status".to_string(), Value::String(status.to_string()));
    let texto = serde_json::to_string(&Value::Object(recibo.clone())).map_err(|e| Error::Json {
        motivo: e.to_string(),
    })?;
    let huella_actual = huella(texto.as_bytes());
    let actor_t = match Actor::nuevo(actor.to_string()) {
        Ok(a) => a,
        Err(_) => crate::importar::actor_de(datos)?,
    };
    // The instant falls back ts → receipt dates → epoch: legacy callers
    // pass non-RFC3339 stamps (a word, a local date) that the old mirror
    // event stored verbatim; the typed event must still be valid.
    let en_t = match Instante::nuevo(ts.to_string()) {
        Ok(i) => i,
        Err(_) => match crate::importar::instante_de(datos) {
            Ok(i) => i,
            Err(_) => Instante::nuevo(crate::importar::EPOCA).map_err(|e| Error::Json {
                motivo: e.to_string(),
            })?,
        },
    };
    let tx = base.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut vigente = proyeccion::leer(&tx, id)?;
    // A receipt rewrite that restates the open PR at the signed head keeps
    // the signature (and a queued order stays queued): the receipt cannot
    // say «signed» or «queued», those came as their own events.
    let destino = match (&vigente, &destino) {
        (Some(p), Estado::PrAbierta { head: Some(h), .. })
            if matches!(p.estado(), Estado::Firmada { head: Some(f) } if f == h)
                || matches!(p.estado(), Estado::EnColaMerge) =>
        {
            p.estado().clone()
        }
        _ => destino.clone(),
    };
    let eventos = derivar::eventos_hasta(
        vigente.as_ref(),
        id,
        datos,
        &destino,
        origen,
        &actor_t,
        &en_t,
    )?;
    for (k, evento) in eventos.iter().enumerate() {
        let actual = match vigente.take() {
            Some(p) => p,
            None => {
                let ticket = crate::importar::nuevo(
                    origen,
                    crate::importar::texto_o(datos, "ticket", id.as_str()),
                    relay_core::ids::Ticket::nuevo,
                )?;
                Pedido::nuevo(
                    id.clone(),
                    ticket,
                    crate::importar::texto_o(datos, "branch", "importada").to_string(),
                )
            }
        };
        // Pure re-check inside the transaction: a rejection drops `tx`
        // without committing, so no event or receipt row survives.
        let paso = relay_core::aplicar(&actual, evento)?;
        let origen_evento = if k == 0 {
            origen.to_string()
        } else {
            format!("{origen}#{k}")
        };
        escribir(&tx, evento, &paso, &origen_evento)?;
        vigente = Some(paso.nuevo_pedido().clone());
    }
    tx.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(id) DO UPDATE SET datos = excluded.datos, huella = excluded.huella,
         sufijo = excluded.sufijo, ts = excluded.ts",
        params![id.as_str(), texto, huella_actual, extension, ts],
    )?;
    tx.commit()?;
    Ok(Value::Object(recibo))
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
