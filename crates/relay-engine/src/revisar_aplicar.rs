//! MOTOR-REVISAR native: `relay dev_worktree revisar <id> ok|devuelve`
//! writes the PM/PO verdict on the receipt (was `worktree/review.py`).
//! `devuelve` moves the receipt to `superseded` in the same step, so the
//! single writer records `Evento::Devuelto` (an invalid transition for the
//! current state fails and writes nothing); the derived board already shows
//! the request as returned from the receipt revision, so no `status marcar`
//! recipe is printed. `ok` retries the auto-merge of the receipt's PR.
//! The decision itself is [`crate::revisar::op_review`].

use crate::avisos_real::buzon_de_rol;
use crate::merge_auto::{merge_si_cumple, Auto, Resultado, Veredicto};
use crate::proyeccion::recibos::leer_registro;
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::PedidoId;
use relay_core::GitHub;
use relay_git::arbol::Git;
use relay_request::recibo_escritor::{self, Cambio};
use serde_json::{json, Map, Value};
use std::path::Path;

pub struct Revision<'a> {
    pub root: &'a Path,
    pub id: &'a str,
    pub veredicto: &'a str,
    pub motivo: &'a str,
    /// Closed `--causa` of a `devuelve` (METRICAS-POR-PR); empty for `ok`.
    pub causa: &'a str,
    /// `AGENT_RELAY_BUZON` of the reviewer.
    pub por: &'a str,
    pub git: &'a dyn Git,
    pub forja: &'a dyn GitHub,
    pub relay: &'a Path,
}

/// What `revisar` did: the summary row. `marcar` stays for callers that
/// print one; `devuelve` no longer carries a recipe (the `Devuelto` event
/// plus the receipt revision already derive `returned` on the board).
#[derive(Debug)]
pub struct Hecho {
    pub fila: Value,
    pub marcar: Option<String>,
}

fn recibo(root: &Path, id: &str) -> Option<Value> {
    // A `--retry` launch never projects the file: the native receipt stands
    // in through the single table-first reader.
    crate::receipt_base::show(root, id)
}

fn texto<'a>(v: &'a Value, clave: &str) -> Option<&'a str> {
    v.get(clave).and_then(Value::as_str)
}

/// Records `Devuelto` through the single writer with the reviewer as actor:
/// an invalid transition for the current state fails and nothing is
/// written. Legacy receipts without a projection seed as history first
/// (CONS-MAQUINA R2), exactly like the other live writers.
fn registrar_devuelto(root: &Path, id: &str, por: &str, revision: &Value) -> Result<(), String> {
    let pid = PedidoId::nuevo(id).map_err(|e| e.to_string())?;
    let fecha = texto(revision, "fecha").unwrap_or_default().to_string();
    let evento = Evento::Devuelto {
        pedido: pid.clone(),
        motivo: texto(revision, "motivo").unwrap_or_default().to_string(),
        actor: Actor::nuevo(por).map_err(|e| e.to_string())?,
        en: Instante::nuevo(fecha.clone()).map_err(|e| e.to_string())?,
    };
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
    if let Some(doc) = crate::receipt_base::show(root, id) {
        crate::receipt_base::sembrar_si_sin_proyeccion(
            &mut base,
            root,
            &pid,
            &doc,
            &fecha,
            por,
            &format!("revisar-semilla/{id}"),
        )?;
    }
    let n = relay_log::next_event_id(&base).map_err(|e| e.to_string())?;
    relay_log::registrar(&mut base, &evento, &format!("revisar:{id}#{n}"), None)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn revisar(r: &Revision) -> Result<Hecho, String> {
    let entry = leer_registro(r.root)
        .into_iter()
        .find(|e| texto(e, "id") == Some(r.id))
        .unwrap_or_else(|| json!({}));
    let datos = recibo(r.root, r.id);
    let actual = datos.clone().unwrap_or_else(|| json!({}));
    let ticket = texto(&entry, "ticket").or_else(|| texto(&actual, "ticket"));
    let po = buzon_de_rol(r.root, "po").unwrap_or_default();
    let es_pm = !r.por.is_empty() && (r.por == po || r.por.starts_with("PM-"));
    let respuesta = crate::revisar::review(
        r.id,
        r.veredicto,
        r.motivo,
        r.causa,
        r.por,
        texto(&entry, "pm"),
        &po,
        es_pm,
        datos.is_some(),
        texto(&actual, "commit"),
        ticket,
    )?;
    let mut revision = respuesta.revision;
    revision["fecha"] = json!(relay_gate::delivery::iso_utc(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    ));
    let devuelve = r.veredicto == "devuelve";
    if devuelve {
        // The verdict is the event: record it before the receipt lands, so
        // an invalid transition fails with nothing written. The receipt
        // step below then only restates the row (`alcanza`): no second event.
        registrar_devuelto(r.root, r.id, r.por, &revision)?;
    }
    let mut cambio = Map::new();
    cambio.insert("revision".into(), revision.clone());
    if devuelve {
        // The receipt restates the recorded verdict (`alcanza`, no second
        // event): `motivo` is the `Devuelto` the single writer just recorded,
        // `causa` rides on top (like `descartar`) so the typed `Devuelto` a
        // later supersede derives carries it. The free-text motive stays
        // inside the revision only.
        cambio.insert("motivo".into(), revision["motivo"].clone());
        cambio.insert("causa".into(), json!(r.causa.trim()));
    }
    let escrito = recibo_escritor::actualizar(
        r.root,
        r.id,
        &Cambio {
            a: devuelve.then(|| "superseded".to_string()),
            datos: cambio,
            ..Cambio::default()
        },
        "revisar",
    )?;
    let pr = escrito.get("pr").and_then(Value::as_u64);
    let mut fila = json!({
        "id": r.id, "veredicto": revision["veredicto"], "commit": revision["commit"],
        "por": revision["por"], "motivo": revision["motivo"], "fecha": revision["fecha"],
        "ticket": ticket, "pr": pr,
    });
    if devuelve {
        // The derived board already shows the request as returned from the
        // receipt revision, so no manual `status marcar` recipe is printed.
        // `causa` stays on the row (like the receipt top level) for metrics.
        fila["causa"] = revision["causa"].clone();
        return Ok(Hecho { fila, marcar: None });
    }
    if let Some(pr) = pr {
        let auto = merge_si_cumple(&Auto {
            root: r.root,
            pr,
            sha: None,
            git: r.git,
            forja: r.forja,
            relay: r.relay,
        })?;
        fila["merge_auto"] = match auto {
            Veredicto::Procede(Resultado::Encolado(_)) => json!("merge-encolado"),
            Veredicto::Procede(Resultado::Rechazado(m)) => {
                json!({"estado": "merge-rechazado", "motivo": m})
            }
            Veredicto::Procede(Resultado::Pendiente(_)) => json!("merge-pendiente"),
            Veredicto::NoProcede(_) => Value::Null,
        };
    }
    Ok(Hecho { fila, marcar: None })
}
