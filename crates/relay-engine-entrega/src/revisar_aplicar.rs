//! MOTOR-REVISAR native: `relay dev_worktree revisar <id> ok|devuelve`
//! writes the PM/PO verdict on the receipt (was `worktree/review.py`).
//! `devuelve` moves the receipt to `superseded` in the same step, so the
//! single writer records `Evento::Devuelto{review}` (an invalid transition
//! for the current state fails and writes nothing) and the motor's rework
//! follows it; the derived board already shows the request as returned from
//! the receipt revision, so no `status marcar` recipe is printed. `ok`
//! records the approval and retries the auto-merge of the receipt's PR.
//! The decision itself is [`relay_engine_base::revisar::op_review`]. `anula`
//! ([`anular`]) undoes a wrong return before its rework starts.

use relay_config::buzon_de_rol_en;
use relay_core::evento::{Actor, ApprovalSource, Evento, Instante, ReturnCause};
use relay_core::ids::PedidoId;
use relay_core::json::texto_opt;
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
    relay_engine_base::receipt_base::show(root, id)
}

/// Records `evento` through the single writer, seeding the projection from
/// the receipt first when the order has none (legacy receipts, CONS-MAQUINA
/// R2), exactly like the other live writers.
fn registrar_en_log(
    root: &Path,
    id: &str,
    por: &str,
    revision: &Value,
    evento: Evento,
) -> Result<(), String> {
    let pid = PedidoId::nuevo(id).map_err(|e| e.to_string())?;
    let fecha = texto_opt(revision, "fecha").unwrap_or_default().to_string();
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
    if let Some(doc) = relay_engine_base::receipt_base::show(root, id) {
        relay_engine_base::receipt_base::sembrar_si_sin_proyeccion(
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

/// Records `Devuelto` through the single writer with the reviewer as actor:
/// an invalid transition for the current state fails and nothing is
/// written. Legacy receipts without a projection seed as history first
/// (CONS-MAQUINA R2), exactly like the other live writers.
fn registrar_devuelto(root: &Path, id: &str, por: &str, revision: &Value) -> Result<(), String> {
    let pid = PedidoId::nuevo(id).map_err(|e| e.to_string())?;
    let fecha = texto_opt(revision, "fecha").unwrap_or_default().to_string();
    let evento = Evento::Devuelto {
        pedido: pid.clone(),
        motivo: texto_opt(revision, "motivo")
            .unwrap_or_default()
            .to_string(),
        actor: Actor::nuevo(por).map_err(|e| e.to_string())?,
        en: Instante::nuevo(fecha.clone()).map_err(|e| e.to_string())?,
        cause: Some(ReturnCause::Review),
    };
    registrar_en_log(root, id, por, revision, evento)
}

/// Records the PM's `ok` over the reviewed head as its `Approved`
/// (EVENTO-APROBADA). It is accepted, never required: the merge decision
/// demands the PO's signature (REVISION-UNICA-PO). An order already queued
/// on an approval of this head keeps it: nothing new to record.
fn registrar_ok(
    root: &Path,
    id: &str,
    por: &str,
    revision: &Value,
    head: &str,
) -> Result<(), String> {
    let pedido = PedidoId::nuevo(id).map_err(|e| e.to_string())?;
    if let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(root)) {
        if crate::cohorte_eventos::aprobada_en_cola(&base, &pedido, head)? {
            return Ok(());
        }
    }
    let evento = Evento::Approved {
        pedido,
        head: relay_core::ids::Sha::nuevo(head).map_err(|e| e.to_string())?,
        source: ApprovalSource::Pm,
        actor: Actor::nuevo(por).map_err(|e| e.to_string())?,
        en: Instante::nuevo(texto_opt(revision, "fecha").unwrap_or_default())
            .map_err(|e| e.to_string())?,
        harness: None,
        sesion: None,
        nota: None,
        sin_revisores: None,
    };
    registrar_en_log(root, id, por, revision, evento)
}

pub fn revisar(r: &Revision) -> Result<Hecho, String> {
    let entry = relay_log::launches_at(r.root)
        .into_iter()
        .find(|e| texto_opt(e, "id") == Some(r.id))
        .unwrap_or_else(|| json!({}));
    let datos = recibo(r.root, r.id);
    let actual = datos.clone().unwrap_or_else(|| json!({}));
    let ticket = texto_opt(&entry, "ticket").or_else(|| texto_opt(&actual, "ticket"));
    let po = buzon_de_rol_en(r.root, "po").unwrap_or_default();
    let cfg = relay_engine::avisos_real::config_de(r.root);
    let es_pm = relay_config::roles::es_pm(r.por, &cfg);
    // A request the PO created has no owning PM: any PM may review it.
    let propio = texto_opt(&actual, "propio").is_some();
    let dueno = if propio && es_pm {
        Some(r.por)
    } else {
        texto_opt(&entry, "pm")
    };
    let respuesta = relay_engine_base::revisar::review(
        r.id,
        r.veredicto,
        r.motivo,
        r.causa,
        r.por,
        dueno,
        &po,
        es_pm,
        datos.is_some(),
        texto_opt(&actual, "commit"),
        ticket,
    )?;
    let mut revision = respuesta.revision;
    revision["fecha"] = json!(relay_gate::delivery::iso_utc(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    ));
    let devuelve = r.veredicto == "devuelve";
    // The review event binds the registered head (the receipt revision keeps
    // the dev commit): validated before any write, recorded after it.
    let head_ok = if devuelve {
        None
    } else {
        let head = texto_opt(&actual, "pr_head")
            .filter(|h| !h.is_empty())
            .or_else(|| texto_opt(&actual, "commit"))
            .unwrap_or_default();
        relay_core::ids::Sha::nuevo(head)
            .map_err(|e| format!("{}: el head a revisar no es un sha válido ({e})", r.id))?;
        Some(head.to_string())
    };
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
    if let Some(head) = head_ok {
        // The review is the merge fact: it leaves its own event over the
        // registered head (the receipt revision stays as the legacy view
        // the brakes read).
        registrar_ok(r.root, r.id, r.por, &revision, &head)?;
    }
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
        // REWORK-POR-MOTOR: the reviewer's return is the input of the
        // motor's rework (round 1-2 relaunch, the third escalates), exactly
        // like the supervisor's `resolve return`.
        if let Err(e) = relay_engine::rework::tras_devuelto(r.root, r.id) {
            eprintln!("revisar: rework no encolado: {e}");
        }
        return Ok(Hecho { fila, marcar: None });
    }
    // REVISORES-AL-REGISTRAR: the reviewer verdicts of this head are shown,
    // never demanded here (their round decides on its own, VEREDICTO-COMBINADO).
    fila["revisiones"] = json!(relay_engine::revisores::linea_para_revisar(r.root, r.id));
    if pr.is_some() {
        // FLUJO-COLA-AL-MOTOR: the review is recorded; the drainer decides
        // the enqueue (`merge_auto::encolar_listas`) and reports it.
        crate::merge_encolar::despertar_drenador(r.root.parent().unwrap_or(r.root), r.relay);
        fila["merge_auto"] = json!("drenador-despertado");
    }
    Ok(Hecho { fila, marcar: None })
}

/// `revisar <id> anula --motivo M` (DEVOLUCION-ANULADA): undoes a wrong
/// return while its rework still waits in the queue. The single writer
/// records `DevolucionAnulada` on the PR's last registered head (the table
/// refuses it once the attempt has a session) and restates the receipt as
/// `registrado`; the queued rework replaced that row, so its PR identity
/// (`pr`, `pr_head`, `commit`, `branch`) comes back from the typed events
/// and the rework's queue fields leave.
pub fn anular(root: &Path, id: &str, motivo: &str, por: &str) -> Result<Value, String> {
    if motivo.trim().is_empty() {
        return Err("anula exige --motivo: por qué la devolución fue errónea".to_string());
    }
    // Only a rework still waiting (`.json`) is undone: a claimed or launched
    // stage belongs to the launcher already.
    if relay_log::proyectar_recibo::queue_entry_at(root, id).is_some_and(|e| e.suffix != ".json") {
        return Err(format!(
            "{id}: el lanzador ya tomó el rework; la devolución ya no se anula"
        ));
    }
    let pid = PedidoId::nuevo(id).map_err(|e| e.to_string())?;
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
    let pedido = relay_log::proyeccion::leer(&base, &pid)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{id}: pedido sin proyección"))?;
    let intento = pedido
        .intentos()
        .last()
        .map(|i| i.id().clone())
        .ok_or_else(|| format!("{id}: pedido sin intentos"))?;
    let pr = pedido
        .pr()
        .ok_or_else(|| format!("{id}: el pedido no registra PR; nada a qué volver"))?;
    let cabeza =
        |tipo: &str| relay_log::objeto::ultimo_head(&base, id, tipo).map_err(|e| e.to_string());
    let head = cabeza("PrAbierta")?.ok_or_else(|| format!("{id}: sin head de PR registrado"))?;
    let commit = cabeza("Entregado")?.unwrap_or_else(|| head.clone());
    let head_sha = relay_core::ids::Sha::nuevo(&head).map_err(|e| e.to_string())?;
    let fecha = relay_gate::delivery::iso_utc(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    );
    let evento = Evento::DevolucionAnulada {
        pedido: pid,
        intento,
        head: head_sha,
        motivo: motivo.trim().to_string(),
        actor: Actor::nuevo(por).map_err(|e| e.to_string())?,
        en: Instante::nuevo(fecha.clone()).map_err(|e| e.to_string())?,
    };
    let n = relay_log::next_event_id(&base).map_err(|e| e.to_string())?;
    relay_log::registrar(&mut base, &evento, &format!("revisar-anula:{id}#{n}"), None)
        .map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(
        relay_engine_base::lanzador::tick::qdir(root).join(format!("{id}.json")),
    );
    let mut datos = Map::new();
    datos.insert("pr".into(), json!(pr.get()));
    datos.insert("pr_head".into(), json!(head));
    datos.insert("commit".into(), json!(commit));
    datos.insert("branch".into(), json!(pedido.rama()));
    datos.insert(
        "revision".into(),
        json!({"veredicto": "anulada", "por": por, "motivo": motivo.trim(), "fecha": fecha}),
    );
    recibo_escritor::actualizar(
        root,
        id,
        &Cambio {
            datos,
            quitar: ["retry", "retry_sha", "prompt"].map(String::from).to_vec(),
            ..Cambio::default()
        },
        "revisar",
    )?;
    Ok(json!({
        "id": id, "veredicto": "anulada", "pr": pr.get(), "head": head,
        "por": por, "motivo": motivo.trim(),
    }))
}
