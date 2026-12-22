//! Escritor unico: `registrar` y el latido reservado del check.
//!
//! `registrar` abre `BEGIN IMMEDIATE`, lee la proyeccion, valida `--esperado`
//! y aplica la tabla pura. Ante rechazo (o foto vieja) devuelve el error sin
//! commitear: la transaccion cae y no queda ninguna fila nueva.

use relay_core::efecto::Efecto;
use relay_core::estado::{Estado, Pedido};
use relay_core::evento::{Actor, ApprovalSource, CausaCaida, Evento, Instante, ReturnCause};
use relay_core::ids::{ArbolId, IntentoId, PedidoId, SesionId, Sha, Ticket};
use relay_core::transicion::Transicion;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

use crate::importar::{pr_de, sha_de, texto_o};
use crate::proyectar_recibo::{estado_legacy, fila_cruda, huella, ruta_recibo, sufijo, SUFIJOS};
use crate::{es_reservado, importar_derivar, proyeccion, Error, Origen, TIPO_LATIDO_CHECK};
use relay_core::json::texto_opt;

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

/// Con `eventos` sin hechos de pedidos, trae primero el estado legacy
/// (RUST-21). Gate facts (`gate.finished`, FUENTE-UNICA-S5) and mailbox
/// facts (`mensaje.*`, FUENTE-UNICA-S3) do not count: a database born from
/// a gate run or a mailbox send must still import the legacy receipts
/// before the first real event, exactly like an empty database did.
fn auto_importar(base: &mut Connection) -> Result<(), Error> {
    let total: i64 = base.query_row(
        "SELECT COUNT(*) FROM eventos WHERE tipo <> ?1 AND tipo NOT LIKE 'mensaje.%'",
        [crate::gate::TIPO],
        |fila| fila.get(0),
    )?;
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
    origen: &Origen,
) -> Result<(), Error> {
    // El número del origen se lee aquí dentro, con la transacción del
    // escritor ya abierta: ningún otro proceso puede llevarse el mismo id.
    let origen = origen.resolver(tx)?;
    let plano = serde_json::to_value(evento).map_err(|e| Error::Json {
        motivo: e.to_string(),
    })?;
    let dentro = cuerpo(&plano)?.clone();
    let actor = campo_texto(&dentro, "actor")?;
    let ts = crate::ts_utc(&campo_texto(&dentro, "en")?);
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
    if matches!(
        evento,
        Evento::Mergeada { .. }
            | Evento::Cerrado { .. }
            | Evento::Descartado { .. }
            | Evento::EncoladaMerge { .. }
            | Evento::Approved {
                source: ApprovalSource::Supervisor,
                ..
            }
            | Evento::Devuelto { .. }
            | Evento::Reintentado { .. }
    ) {
        cerrar_compromisos(tx, evento, transicion.nuevo_pedido(), &ts)?;
    }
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
            Efecto::LaunchReviewers { head } => {
                // One round per (order, head): restating a head never
                // queues a second one (RONDA-POR-HEAD).
                let cuerpo = serde_json::json!({
                    "pedido": evento.pedido().as_str(),
                    "tipo": "LaunchReviewers",
                    "head": head.as_str(),
                })
                .to_string();
                let clave = format!("{}:revisores:{}", evento.pedido().as_str(), head.as_str());
                tx.execute(
                    "INSERT OR IGNORE INTO outbox(clave, destinatario, cuerpo, entregado_ts)
                     VALUES(?1, ?2, ?3, NULL)",
                    params![clave, relay_core::efecto::DESTINO_REVISORES, cuerpo],
                )?;
            }
            Efecto::Detener { sesion } => {
                let cuerpo = serde_json::json!({"pedido": evento.pedido().as_str(), "tipo": "Detener", "sesion": sesion.as_str()}).to_string();
                let clave = format!("{}:detener:{}", evento.pedido().as_str(), sesion.as_str());
                tx.execute(
                    "INSERT OR IGNORE INTO outbox(clave, destinatario, cuerpo, entregado_ts) VALUES(?1, ?2, ?3, NULL)",
                    params![clave, relay_core::efecto::DESTINO_DETENER, cuerpo],
                )?;
            }
            Efecto::StopReviewers => {
                // One stop per order: merge, close and discard share the key.
                let cuerpo = serde_json::json!({"pedido": evento.pedido().as_str(), "tipo": "StopReviewers"}).to_string();
                let clave = format!("{}:detener-revisores", evento.pedido().as_str());
                tx.execute(
                    "INSERT OR IGNORE INTO outbox(clave, destinatario, cuerpo, entregado_ts) VALUES(?1, ?2, ?3, NULL)",
                    params![clave, relay_core::efecto::DESTINO_DETENER_REVISORES, cuerpo],
                )?;
            }
            Efecto::RetirarWorktree { pedido } => {
                let cuerpo =
                    serde_json::json!({"pedido": pedido.as_str(), "tipo": "RetirarWorktree"})
                        .to_string();
                let clave = format!("{}:retirar-worktree", pedido.as_str());
                tx.execute(
                    "INSERT OR IGNORE INTO outbox(clave, destinatario, cuerpo, entregado_ts) VALUES(?1, ?2, ?3, NULL)",
                    params![clave, relay_core::efecto::DESTINO_RETIRAR, cuerpo],
                )?;
            }
            Efecto::CerrarPr => {
                // One close per order: discard and close share the key.
                let cuerpo = serde_json::json!({
                    "pedido": evento.pedido().as_str(),
                    "tipo": "CerrarPr",
                })
                .to_string();
                let clave = format!("{}:cerrar-pr", evento.pedido().as_str());
                tx.execute(
                    "INSERT OR IGNORE INTO outbox(clave, destinatario, cuerpo, entregado_ts) VALUES(?1, ?2, ?3, NULL)",
                    params![clave, relay_core::efecto::DESTINO_CERRAR_PR, cuerpo],
                )?;
            }
            Efecto::Escalar { class } => {
                // ESTADO-ESCALADO: one row per order and class; the drain
                // opens the single commitment to the `po` role (never a
                // mailbox literal) and sends it the decision request.
                let cuerpo = serde_json::json!({
                    "pedido": evento.pedido().as_str(),
                    "tipo": "Escalated",
                    "clase": class.as_str(),
                })
                .to_string();
                let clave = format!("{}:escalar:{}", evento.pedido().as_str(), class.as_str());
                tx.execute(
                    "INSERT OR IGNORE INTO outbox(clave, destinatario, cuerpo, entregado_ts)
                     VALUES(?1, ?2, ?3, NULL)",
                    params![clave, "po", cuerpo],
                )?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// COMPROMISO-CIERRA-EN-TERMINAL: the terminal event and the end of what
/// was owed on its PR (and, once integrated, its ticket) are one act,
/// written in the same transaction. A discard ends the PR only: the ticket
/// is relaunched, so its commitment stays (owner 2026-12-12). The PR number comes from the projection, else from the
/// receipt row, which also names the repo.
fn cerrar_compromisos(
    tx: &rusqlite::Transaction<'_>,
    evento: &Evento,
    pedido: &Pedido,
    ts: &str,
) -> Result<(), Error> {
    let (pr_recibo, repo): (Option<String>, Option<String>) = tx
        .query_row(
            "SELECT CAST(json_extract(datos, '$.pr') AS TEXT), json_extract(datos, '$.pr_repo')
               FROM recibos WHERE id = ?1",
            [evento.pedido().as_str()],
            |f| Ok((f.get(0)?, f.get(1)?)),
        )
        .optional()?
        .unwrap_or_default();
    let num = pedido
        .pr()
        .map(relay_core::ids::NumeroPr::get)
        .or_else(|| pr_recibo.and_then(|n| n.parse().ok()))
        .filter(|n| *n > 0);
    let repo = repo.filter(|r| !r.is_empty());
    let cuando = cuando_de(ts);
    let cierre = format!("hecho: {} ({})", evento.nombre(), evento.pedido().as_str());
    // ESTADO-ESCALADO: the supervisor's act, the queue's movement or a
    // discard ends what the escalation owed on the order itself, in the
    // same transaction (one commitment per order).
    let cierra_pedido = matches!(
        evento,
        Evento::Mergeada { .. }
            | Evento::Cerrado { .. }
            | Evento::Descartado { .. }
            | Evento::EncoladaMerge { .. }
            | Evento::Approved {
                source: ApprovalSource::Supervisor,
                ..
            }
            | Evento::Devuelto {
                cause: Some(ReturnCause::Supervisor),
                ..
            }
    );
    if cierra_pedido {
        let objeto = format!("pedido:{}", evento.pedido().as_str());
        for e in crate::compromiso::abiertas_objeto(tx, &objeto)? {
            crate::compromiso::cerrar(tx, &e.para, &e.id, &cierre, &cuando)?;
        }
    }
    // The PR and ticket obligations end only on the terminal facts, as
    // before: an approval, a return or the queue's movement is not the PR's
    // end. A returned head and a new attempt do end the PR obligation they
    // were waiting on (2026-12-21: #2217 kept its `pr:N@head` open after
    // `Devuelto`, escalated to the owner and blocked the stop hook); the new
    // attempt opens its own when its PR registers.
    if matches!(
        evento,
        Evento::Mergeada { .. } | Evento::Cerrado { .. } | Evento::Descartado { .. }
    ) {
        crate::compromiso::cerrar_en_terminal(
            tx,
            num.map(|n| (n, repo.as_deref())),
            (!matches!(evento, Evento::Descartado { .. })).then(|| pedido.ticket().as_str()),
            &cierre,
            &cuando,
        )?;
    } else if matches!(evento, Evento::Devuelto { .. } | Evento::Reintentado { .. }) {
        crate::compromiso::cerrar_en_terminal(
            tx,
            num.map(|n| (n, repo.as_deref())),
            None,
            &cierre,
            &cuando,
        )?;
    }
    Ok(())
}

/// A commitment's closing instant, in the mailbox stamp the rows carry.
fn cuando_de(ts: &str) -> String {
    relay_core::epoch_of(ts).map_or_else(|| ts.to_string(), relay_core::fmt_cuando)
}

/// Registra el evento: aplica la tabla y persiste evento + proyeccion +
/// avisos en una sola transaccion. Devuelve la transicion aplicada.
pub fn registrar(
    base: &mut Connection,
    evento: &Evento,
    origen: impl Into<Origen>,
    esperado: Option<&Pedido>,
) -> Result<Transicion, Error> {
    let origen = origen.into();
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
    let desde = crate::consultas::ultimo_id_evento(&tx)?;
    escribir(&tx, evento, &transicion, &origen)?;
    // La reparación `Devuelto` → `Mergeado` también reexpresa el recibo a
    // `mergeado` en la misma transacción: si el recibo quedara en
    // `superseded`, la derivación lo leería sin entrega y el lanzador
    // relanzaría el ticket mergeado. Solo esta transición: el recibo
    // `delivered` es el conjunto vivo de la cola de merge
    // (`vivos_de_pr`/`vivos_de_linea`, `pedidos_de_pr`) y los eventos
    // `Approved`/`EncoladaMerge`/`Devuelto` deben dejarlo quieto.
    // `Descartado` is reexpressed too: the receipt leaves every live set
    // for good. Without it a typed transition (`relay request transition`)
    // left the row on its old status and the reconciler re-decided that
    // receipt every pass (2026-12-16, mcview: `Descartado` events over
    // `sin_entrega` rows).
    // DEVOLUCION-ANULADA restates it too: the queued rework row goes back
    // to the PR it had (`registrado`, `.delivery`), leaving the queue.
    if matches!(transicion.nuevo_pedido().estado(), Estado::Descartado)
        || matches!(evento, Evento::DevolucionAnulada { .. })
        || matches!(vigente.estado(), Estado::Devuelto)
            && matches!(transicion.nuevo_pedido().estado(), Estado::Mergeado)
    {
        let plano = serde_json::to_value(evento).map_err(|e| Error::Json {
            motivo: e.to_string(),
        })?;
        let ts = campo_texto(cuerpo(&plano)?, "en")?;
        reexpresar_recibo(
            &tx,
            evento.pedido(),
            transicion.nuevo_pedido().estado(),
            &ts,
        )?;
    }
    let plano = serde_json::to_value(evento).map_err(|e| Error::Json {
        motivo: e.to_string(),
    })?;
    // COMPROMISO-UNO-POR-OBJETO: a head this event registers closes what
    // was owed on its PR at another head, in the same act.
    let en = cuando_de(&campo_texto(cuerpo(&plano)?, "en")?);
    crate::compromiso::cerrar_heads_viejos(&tx, desde, &en)?;
    tx.commit()?;
    Ok(transicion)
}

/// Reexpresa la fila de `recibos` al estado legado de `nuevo`, en la
/// transacción de quien llama (el camino compartido `registrar`): ningún
/// evento tipado deja el recibo atrás. Solo se mueve el `status` (con su
/// `huella`, `sufijo` y `ts`); el resto del documento —`commit`,
/// `project`, `linea`— se conserva. Sin fila no hay nada que reexpresar.
fn reexpresar_recibo(
    tx: &rusqlite::Transaction<'_>,
    pedido: &PedidoId,
    nuevo: &Estado,
    ts: &str,
) -> Result<(), Error> {
    let fila: Option<String> = tx
        .query_row(
            "SELECT datos FROM recibos WHERE id = ?1",
            [pedido.as_str()],
            |f| f.get(0),
        )
        .optional()?;
    let Some(texto_previo) = fila else {
        return Ok(());
    };
    let mut datos: Value = match serde_json::from_str(&texto_previo) {
        Ok(v) => v,
        Err(_) => return Ok(()),
    };
    let Some(mapa) = datos.as_object_mut() else {
        return Ok(());
    };
    let legado = estado_legacy(nuevo);
    if mapa.get("status").and_then(Value::as_str) == Some(legado) {
        return Ok(());
    }
    mapa.insert("status".to_string(), Value::String(legado.to_string()));
    mapa.insert("id".to_string(), Value::String(pedido.as_str().to_string()));
    let texto = serde_json::to_string(&Value::Object(mapa.clone())).map_err(|e| Error::Json {
        motivo: e.to_string(),
    })?;
    let huella_actual = huella(texto.as_bytes());
    tx.execute(
        "UPDATE recibos SET datos = ?2, huella = ?3, sufijo = ?4, ts = ?5 WHERE id = ?1",
        params![pedido.as_str(), texto, huella_actual, sufijo(nuevo), ts],
    )?;
    Ok(())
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
        Estado::Approved { .. } => Estado::Approved {
            head: sha_de(datos, &["pr_head", "commit", "base"]),
        },
        otro => otro,
    })
}

/// Head of the last approval (`Approved`, or a legacy `Firmada`) recorded
/// for `id`, if any. A queued order's state carries no head, so this is how
/// a receipt restatement is told apart from a new head (COLA-HEAD-NUEVO).
fn ultimo_head_firmado(tx: &rusqlite::Transaction<'_>, id: &PedidoId) -> Option<Sha> {
    let head: String = tx
        .query_row(
            &format!(
                "SELECT {} FROM eventos WHERE pedido = ?1 AND tipo IN ('Approved', 'Firmada') \
                 ORDER BY id DESC LIMIT 1",
                crate::consultas::HEAD_APROBADO
            ),
            [id.as_str()],
            |fila| fila.get(0),
        )
        .optional()
        .ok()??;
    Sha::nuevo(head).ok()
}

/// Whether `actual` already stands for `destino`: a legacy-refined target
/// may leave `pr`/`head` unknown (`None`), which any carried value satisfies.
fn alcanza(actual: &Estado, destino: &Estado) -> bool {
    match (actual, destino) {
        (
            Estado::PrAbierta {
                pr: pr_a,
                head: head_a,
            },
            Estado::PrAbierta {
                pr: pr_d,
                head: head_d,
            },
        ) => (pr_d.is_none() || pr_d == pr_a) && (head_d.is_none() || head_d == head_a),
        (Estado::Approved { head: head_a }, Estado::Approved { head: head_d }) => {
            head_d.is_none() || head_d == head_a
        }
        _ => actual == destino,
    }
}

/// The fail-closed live-write error: order, stored state, requested state.
fn jump(id: &PedidoId, vigente: &str, destino: &Estado, motivo: String) -> Error {
    Error::ReceiptJump {
        pedido: id.as_str().to_string(),
        vigente: vigente.to_string(),
        destino: destino.nombre().to_string(),
        motivo,
    }
}

/// The next attempt id after the stored attempts (`I-{n}` by construction
/// from the stored projection, never invented for a missing attempt).
fn next_attempt(vigente: &Pedido) -> Option<IntentoId> {
    let mut n = vigente.intentos().len() + 1;
    loop {
        if let Ok(id) = IntentoId::nuevo(format!("I-{n}")) {
            if !vigente.intentos().iter().any(|i| i.id() == &id) {
                return Some(id);
            }
        }
        n += 1;
        if n > 10_000 {
            return None;
        }
    }
}

/// Builds the ONE typed event a live receipt write may land on `destino`
/// from the stored projection (CONS-MAQUINA R2). Every field comes from the
/// document or from the stored projection itself; a missing required field
/// or a target that needs an intermediate step is a `ReceiptJump` failure
/// naming the order, the stored state and the requested state. No fill-in
/// values are ever invented here.
fn one_event(
    vigente: &Pedido,
    id: &PedidoId,
    datos: &Value,
    destino: &Estado,
    actor: &Actor,
    en: &Instante,
) -> Result<Evento, Error> {
    let desde = vigente.estado().nombre();
    let multi = |destino: &Estado| {
        jump(
            id,
            desde,
            destino,
            format!(
                "hace falta más de un paso desde {desde}; emite primero el evento intermedio tipado"
            ),
        )
    };
    let vivo = vigente.intentos().last();
    let intento_vivo = || -> Result<IntentoId, Error> {
        vivo.map(|i| i.id().clone()).ok_or_else(|| {
            jump(
                id,
                desde,
                destino,
                "el pedido no tiene un intento vivo en la proyección guardada".to_string(),
            )
        })
    };
    let motivo_doc = || -> Result<String, Error> {
        let motivo = texto_o(
            datos,
            "motivo",
            texto_o(datos, "causa", texto_o(datos, "error", "")),
        );
        if motivo.is_empty() {
            Err(jump(
                id,
                desde,
                destino,
                "falta el motivo (motivo/causa/error) en el documento".to_string(),
            ))
        } else {
            Ok(motivo.to_string())
        }
    };
    let head_doc = || -> Result<relay_core::ids::Sha, Error> {
        sha_de(datos, &["pr_head", "commit"]).ok_or_else(|| {
            jump(
                id,
                desde,
                destino,
                "falta el head (pr_head/commit) en el documento".to_string(),
            )
        })
    };
    let intento_doc = || {
        texto_o(datos, "intento", "")
            .parse::<IntentoId>()
            .ok()
            .filter(|_| !texto_o(datos, "intento", "").is_empty())
    };
    let p = || id.clone();
    let a = || actor.clone();
    let t = || en.clone();
    match destino {
        Estado::Alta => Err(multi(destino)),
        Estado::Encolado => match vigente.estado() {
            Estado::Alta => {
                let intento = intento_doc().ok_or_else(|| {
                    jump(
                        id,
                        desde,
                        destino,
                        "falta el intento (intento) en el documento".to_string(),
                    )
                })?;
                let base = sha_de(datos, &["base", "commit"]).ok_or_else(|| {
                    jump(
                        id,
                        desde,
                        destino,
                        "falta la base (base/commit) en el documento".to_string(),
                    )
                })?;
                Ok(Evento::Lanzado {
                    pedido: p(),
                    intento,
                    base,
                    rama: vigente.rama().to_string(),
                    actor: a(),
                    en: t(),
                })
            }
            Estado::Detenido | Estado::Caido | Estado::Devuelto => {
                let intento = intento_doc()
                    .or_else(|| next_attempt(vigente))
                    .ok_or_else(|| multi(destino))?;
                let base = sha_de(datos, &["base", "commit"])
                    .or_else(|| vivo.map(|i| i.base().clone()))
                    .ok_or_else(|| {
                        jump(
                            id,
                            desde,
                            destino,
                            "falta la base (base/commit) en el documento y en la proyección"
                                .to_string(),
                        )
                    })?;
                Ok(Evento::Reintentado {
                    pedido: p(),
                    intento,
                    base,
                    actor: a(),
                    en: t(),
                })
            }
            _ => Err(multi(destino)),
        },
        Estado::Trabajando => {
            let intento = intento_vivo()?;
            let sesion = vivo
                .and_then(|i| i.sesion().cloned())
                .or_else(|| {
                    texto_o(datos, "session", "")
                        .parse::<SesionId>()
                        .ok()
                        .filter(|_| !texto_o(datos, "session", "").is_empty())
                })
                .ok_or_else(|| {
                    jump(
                        id,
                        desde,
                        destino,
                        "falta la sesión (session) en el documento".to_string(),
                    )
                })?;
            Ok(Evento::Arrancado {
                pedido: p(),
                intento,
                sesion,
                actor: a(),
                en: t(),
            })
        }
        Estado::Entregado => Ok(Evento::Entregado {
            pedido: p(),
            intento: intento_vivo()?,
            head: head_doc()?,
            actor: a(),
            en: t(),
        }),
        Estado::EnRevision => {
            let head = head_doc()?;
            let arbol = ArbolId::nuevo(head.as_str().to_string()).map_err(|_| {
                jump(
                    id,
                    desde,
                    destino,
                    "falta el árbol (pr_head/commit) en el documento".to_string(),
                )
            })?;
            Ok(Evento::ARevision {
                pedido: p(),
                arbol,
                actor: a(),
                en: t(),
            })
        }
        Estado::PrAbierta { pr, head } => {
            let pr = (*pr).or_else(|| pr_de(datos)).ok_or_else(|| {
                jump(
                    id,
                    desde,
                    destino,
                    "falta la PR (pr) en el documento".to_string(),
                )
            })?;
            let head = (*head)
                .clone()
                .or_else(|| sha_de(datos, &["pr_head", "commit"]))
                .ok_or_else(|| {
                    jump(
                        id,
                        desde,
                        destino,
                        "falta el head (pr_head/commit) en el documento".to_string(),
                    )
                })?;
            Ok(Evento::PrAbierta {
                pedido: p(),
                pr,
                head,
                actor: a(),
                en: t(),
            })
        }
        Estado::Approved { head } => {
            let head = (*head)
                .clone()
                .or_else(|| sha_de(datos, &["pr_head", "commit", "base"]))
                .ok_or_else(|| {
                    jump(
                        id,
                        desde,
                        destino,
                        "falta el head firmado (pr_head/commit) en el documento".to_string(),
                    )
                })?;
            let harness = texto_opt(datos, "harness").map(str::to_string);
            let sesion = texto_opt(datos, "sesion").map(str::to_string);
            Ok(Evento::Approved {
                pedido: p(),
                head,
                source: ApprovalSource::de_firmante(harness.is_some() || sesion.is_some()),
                actor: a(),
                en: t(),
                harness,
                sesion,
                nota: texto_opt(datos, "nota").map(str::to_string),
                sin_revisores: None,
            })
        }
        Estado::EnColaMerge => Ok(Evento::EncoladaMerge {
            pedido: p(),
            actor: a(),
            en: t(),
        }),
        Estado::Mergeado => Ok(Evento::Mergeada {
            pedido: p(),
            actor: a(),
            en: t(),
            nota: texto_opt(datos, "nota").map(str::to_string),
        }),
        Estado::Cerrado => Ok(Evento::Cerrado {
            pedido: p(),
            actor: a(),
            en: t(),
        }),
        Estado::Detenido => Ok(Evento::Detenido {
            pedido: p(),
            motivo: motivo_doc()?,
            actor: a(),
            en: t(),
        }),
        Estado::Caido => Ok(Evento::Caido {
            pedido: p(),
            intento: intento_vivo()?,
            motivo: motivo_doc()?,
            actor: a(),
            en: t(),
            // LANZAMIENTO-SIN-DEV: the adapter's cause rides the receipt as
            // data; a legacy or unknown value never invents one.
            causa: CausaCaida::parse(texto_o(datos, "causa", "")),
        }),
        Estado::Devuelto => Ok(Evento::Devuelto {
            pedido: p(),
            motivo: motivo_doc()?,
            actor: a(),
            en: t(),
            cause: None,
        }),
        Estado::Escalated { class } => Ok(Evento::Escalated {
            pedido: p(),
            class: *class,
            detail: motivo_doc()?,
            actor: a(),
            en: t(),
        }),
        Estado::Descartado => Ok(Evento::Descartado {
            pedido: p(),
            motivo: motivo_doc()?,
            actor: a(),
            en: t(),
        }),
    }
}

/// Writes a receipt as ONE typed domain event plus its `recibos` projection,
/// in one transaction (CONS-MAQUINA R2, live path). The receipt document is
/// merged over the stored row (stub gate: a partial payload never wipes
/// the launch identity); keys it does not name are kept, and only the
/// explicit removals of [`registrar_recibo_con_quitar`] drop a stored key.
/// A `_ruta` in the payload only carries the stored suffix, never a merge
/// signal. The target state is derived; the write then lands exactly one
/// transition from the stored
/// state, or none when only the payload changes. A target that needs more
/// than one step, a missing required field, or a table rejection fails the
/// whole write with the order, the stored state and the requested state —
/// nothing is written and no field is ever invented. Genesis without a
/// stored projection may only land on a queue stage (`Encolado` carries its
/// launch identity as a typed `Lanzado` when present, `Detenido`/`Devuelto`/`Descartado`
/// stay payload-only queue entries until a launch is recorded); anything
/// further fails. History reconstruction belongs to `importar_recibo`.
/// Returns the receipt document as projected.
#[allow(clippy::too_many_lines)]
pub fn registrar_recibo(
    base: &mut Connection,
    raiz: &Path,
    id: &PedidoId,
    datos: &Value,
    ts: &str,
    actor: &str,
    origen: impl Into<Origen>,
) -> Result<Value, Error> {
    registrar_recibo_modo(base, raiz, id, datos, ts, actor, origen, &[], false)
}

/// Like [`registrar_recibo`], but the stored keys in `quitar` are removed
/// after the payload merges over the stored row. This is the one way a
/// live write drops a key: a key the payload does not name is always kept,
/// and a named removal never comes back from the merge.
#[allow(clippy::too_many_arguments)]
pub fn registrar_recibo_con_quitar(
    base: &mut Connection,
    raiz: &Path,
    id: &PedidoId,
    datos: &Value,
    quitar: &[&str],
    ts: &str,
    actor: &str,
    origen: impl Into<Origen>,
) -> Result<Value, Error> {
    registrar_recibo_modo(base, raiz, id, datos, ts, actor, origen, quitar, false)
}

/// History-only receipt write (CONS-MAQUINA R2): seeds a legacy order from
/// its receipt through the importer's shortest-path derivation
/// (`importar_derivar`), fill-in values included. Only `importar` history
/// reconstruction may call this; the live path is [`registrar_recibo`].
#[allow(clippy::too_many_lines)]
pub(crate) fn registrar_recibo_historial(
    base: &mut Connection,
    raiz: &Path,
    id: &PedidoId,
    datos: &Value,
    ts: &str,
    actor: &str,
    origen: impl Into<Origen>,
) -> Result<Value, Error> {
    registrar_recibo_modo(base, raiz, id, datos, ts, actor, origen, &[], true)
}

#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
fn registrar_recibo_modo(
    base: &mut Connection,
    raiz: &Path,
    id: &PedidoId,
    datos: &Value,
    ts: &str,
    actor: &str,
    origen: impl Into<Origen>,
    quitar: &[&str],
    historial: bool,
) -> Result<Value, Error> {
    let origen = origen.into();
    // Live path: always read the stored row to merge over it; `_ruta` is
    // only a suffix carrier, never a reason to skip the merge. History
    // reconstruction keeps its snapshot semantics (a `_ruta` writes the
    // legacy document whole).
    let previa = if historial && datos.get("_ruta").is_some() {
        None
    } else {
        fila_cruda(base, id)?
    };
    let mut guardada: Option<(Value, String)> = None;
    let (efectivo, ruta_previa) = match (&previa, datos.as_object()) {
        (Some((texto_previo, sufijo_previo)), Some(campos)) => {
            let guardado: Value = serde_json::from_str(texto_previo).map_err(|e| Error::Json {
                motivo: e.to_string(),
            })?;
            guardada = Some((guardado.clone(), sufijo_previo.clone()));
            let mut fusion = guardado.as_object().cloned().unwrap_or_default();
            for (clave, valor) in campos {
                fusion.insert(clave.clone(), valor.clone());
            }
            if !historial {
                for clave in quitar {
                    fusion.remove(*clave);
                }
            }
            let fusion = Value::Object(fusion);
            let ruta = match datos.get("_ruta").and_then(Value::as_str) {
                Some(r) => PathBuf::from(r),
                None if SUFIJOS.contains(&sufijo_previo.as_str()) => {
                    ruta_recibo(raiz, id.as_str(), sufijo_previo)
                }
                None => ruta_recibo(raiz, id.as_str(), sufijo(&destino_refinado(&fusion)?)),
            };
            (fusion, Some(ruta))
        }
        _ => {
            let mut efectivo = datos.clone();
            if !historial {
                if let Some(mapa) = efectivo.as_object_mut() {
                    for clave in quitar {
                        mapa.remove(*clave);
                    }
                }
            }
            (efectivo, None)
        }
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
    // The instant falls back ts → receipt dates: legacy (history) callers
    // pass non-RFC3339 stamps that must still yield a valid typed event, so
    // history keeps the epoch fallback. The live path never invents one:
    // an unparseable stamp with no parseable receipt date fails closed.
    // Whatever parses is stored in UTC: the one normalizer, never a local
    // offset (old rows keep their text and readers normalize it).
    let ts = crate::ts_utc(ts);
    let en_t = match Instante::nuevo(ts.to_string()) {
        Ok(i) => i,
        Err(_) => {
            let del_recibo = texto_opt(datos, "fecha")
                .or_else(|| texto_opt(datos, "created"))
                .and_then(|t| Instante::nuevo(t.to_string()).ok());
            match del_recibo {
                Some(i) => i,
                None if historial => {
                    Instante::nuevo(crate::importar::EPOCA).map_err(|e| Error::Json {
                        motivo: e.to_string(),
                    })?
                }
                None => {
                    return Err(Error::Json {
                        motivo: format!(
                            "instante inválido ({ts}) y sin fecha válida en el documento"
                        ),
                    });
                }
            }
        }
    };
    let tx = base.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let desde = crate::consultas::ultimo_id_evento(&tx)?;
    let mut vigente = proyeccion::leer(&tx, id)?;
    // A receipt rewrite that restates the open PR at the signed head keeps
    // the signature (and a queued order stays queued): the receipt cannot
    // say «signed» or «queued», those came as their own events. A queued
    // order restating the PR at a NEW head is the head-change exit
    // (COLA-HEAD-NUEVO): it falls through, `one_event` emits the single
    // `PrAbierta` event and the table moves it out of the queue with the
    // old signature dropped. `EnColaMerge` carries no head, so the signed
    // head comes from the last approval event; unknown (legacy history
    // without one) keeps the old restatement behavior. A
    // `launching` claim is the launcher owning the queue entry before any
    // session exists: it never moves the machine state (the session lands
    // with `lanzado`, whose `Arrancado` carries it).
    let es_launching = texto_opt(datos, "status") == Some("launching");
    let destino = if es_launching {
        vigente
            .as_ref()
            .map(|p| p.estado().clone())
            .unwrap_or(Estado::Encolado)
    } else {
        let es_mismo_head_en_cola = matches!((&vigente, &destino), (Some(p), Estado::PrAbierta { head: Some(h), .. }) if matches!(p.estado(), Estado::EnColaMerge) && ultimo_head_firmado(&tx, id).is_none_or(|f| &f == h));
        match (&vigente, &destino) {
            (Some(p), Estado::PrAbierta { head: Some(h), .. })
                if matches!(p.estado(), Estado::Approved { head: Some(f) } if f == h)
                    || es_mismo_head_en_cola =>
            {
                p.estado().clone()
            }
            _ => destino.clone(),
        }
    };
    // Whether this write emits a typed event decides the identical-rewrite
    // shortcut below: only a write that emits nothing may skip the row.
    let mut emitio = false;
    if historial {
        // History only: the importer's shortest-path walk (fill-ins live
        // there, never on the live path).
        let eventos = importar_derivar::eventos_hasta(
            vigente.as_ref(),
            id,
            datos,
            &destino,
            origen.prefijo(),
            &actor_t,
            &en_t,
        )?;
        for (k, evento) in eventos.iter().enumerate() {
            let actual = match vigente.take() {
                Some(p) => p,
                None => {
                    let ticket = crate::importar::nuevo(
                        origen.prefijo(),
                        crate::importar::texto_o(datos, "ticket", id.as_str()),
                        Ticket::nuevo,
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
            let origen_evento = origen.para_evento(k);
            escribir(&tx, evento, &paso, &origen_evento)?;
            emitio = true;
            vigente = Some(paso.nuevo_pedido().clone());
        }
    } else if let Some(p) = vigente.as_ref() {
        if !alcanza(p.estado(), &destino) {
            let evento = one_event(p, id, datos, &destino, &actor_t, &en_t)?;
            // Pure re-check inside the transaction: a rejection drops `tx`
            // without committing, so no event or receipt row survives.
            let paso = relay_core::aplicar(p, &evento)
                .map_err(|e| jump(id, p.estado().nombre(), &destino, e.to_string()))?;
            escribir(&tx, &evento, &paso, &origen)?;
            emitio = true;
        }
        // Otherwise only the payload changes: the row below is the write.
    } else {
        // Genesis without a stored projection (live path): only a queue
        // stage may be born here. `Encolado` carrying its launch identity
        // (intento/base/branch/ticket in the document) is born as one typed
        // `Lanzado`; a bare queue placeholder (and a never-launched
        // `Detenido`/`Devuelto`/`Descartado` queue entry) writes only its row until
        // the launcher records the launch. Anything further needs steps
        // nobody emitted: fail closed naming the order and the states.
        match &destino {
            Estado::Encolado => {
                let intento = texto_o(datos, "intento", "")
                    .parse::<IntentoId>()
                    .ok()
                    .filter(|_| !texto_o(datos, "intento", "").is_empty());
                let base = sha_de(datos, &["base", "commit"]);
                let ticket = texto_opt(datos, "ticket").filter(|t| !t.is_empty());
                let branch = texto_opt(datos, "branch").filter(|t| !t.is_empty());
                if let (Some(intento), Some(base), Some(ticket), Some(branch)) =
                    (intento, base, ticket, branch)
                {
                    let ticket = Ticket::nuevo(ticket.to_string()).map_err(|_| {
                        jump(
                            id,
                            "Alta",
                            &destino,
                            "falta un ticket válido en el documento".to_string(),
                        )
                    })?;
                    let semilla = Pedido::nuevo(id.clone(), ticket, branch.to_string());
                    let evento = Evento::Lanzado {
                        pedido: id.clone(),
                        intento,
                        base,
                        rama: branch.to_string(),
                        actor: actor_t.clone(),
                        en: en_t.clone(),
                    };
                    let paso = relay_core::aplicar(&semilla, &evento)
                        .map_err(|e| jump(id, "Alta", &destino, e.to_string()))?;
                    escribir(&tx, &evento, &paso, &origen)?;
                    emitio = true;
                }
            }
            Estado::Detenido | Estado::Devuelto | Estado::Descartado => {}
            otro => {
                return Err(jump(
                    id,
                    "Alta",
                    otro,
                    "sin proyección guardada: el primer evento debe ser Lanzado y este recibo necesitaría más de un paso"
                        .to_string(),
                ));
            }
        }
    }
    // An identical live rewrite that emitted no event is no write at all:
    // the row (ts included) stays as stored, so a repeated pass counts no
    // advance. History never shortcuts — deriving its events is the point,
    // even over an already-identical row, whose projection may lag behind.
    if !historial && !emitio {
        if let Some((guardado, sufijo_previo)) = &guardada {
            if Value::Object(recibo.clone()) == *guardado && extension == sufijo_previo.as_str() {
                return Ok(Value::Object(recibo));
            }
        }
    }
    tx.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(id) DO UPDATE SET datos = excluded.datos, huella = excluded.huella,
         sufijo = excluded.sufijo, ts = excluded.ts",
        params![id.as_str(), texto, huella_actual, extension, ts],
    )?;
    // COMPROMISO-UNO-POR-OBJETO: once the receipt row is current (the feed
    // names the request's PR and repo as written now), a head these events
    // register closes what was owed on its PR at another head.
    crate::compromiso::cerrar_heads_viejos(&tx, desde, &cuando_de(&ts))?;
    tx.commit()?;
    if !historial {
        crate::retencion::retener_logs(raiz, id.as_str(), status);
    }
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
    origen: impl Into<Origen>,
) -> Result<i64, Error> {
    let tx = base.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let origen = origen.into().resolver(&tx)?;
    let ts = crate::ts_utc(ts);
    tx.execute(
        "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
         VALUES(?1, NULL, ?2, '{}', ?3, ?4, ?5)",
        params![alcance, TIPO_LATIDO_CHECK, actor, ts, origen],
    )?;
    let id = tx.last_insert_rowid();
    tx.commit()?;
    Ok(id)
}
