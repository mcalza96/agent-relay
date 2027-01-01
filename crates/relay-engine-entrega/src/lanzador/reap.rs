//! Devs that died without reporting. The caller's probe answers whether a session's last
//! turn failed or was interrupted; this module reads the launch log, dedups
//! by session in `.failed` and returns who to reap; [`cosechar`] projects
//! `sin_entrega` and sends the notice.

use std::collections::BTreeSet;
use std::path::Path;

use relay_core::estado::Estado;
use serde_json::Value;

use relay_engine::revisores;
use relay_engine_base::lanzador::tick::qdir;
use relay_request::recibo_escritor::{self, Cambio};

/// Sessions already reaped, one per line.
pub const FALLIDAS: &str = ".failed";

/// One dev whose session ended failed without a report. No recipient of
/// its own: the notice goes out by its class (`bloqueo`), which resolves
/// to the supervisor; a `pm` copied from the launch record would name a
/// retired mailbox (or the word `None`) and skip that route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Muerto {
    pub id: String,
    pub ticket: String,
    pub sesion: String,
    pub error: String,
}

impl Muerto {
    /// Class of [`Muerto::aviso`]: someone must relaunch or discard, so it
    /// is one the PO box admits.
    pub const CLASE: &'static str = "bloqueo";

    /// The notice to the mailbox that owns the request.
    #[must_use]
    pub fn aviso(&self) -> String {
        format!(
            "[bloqueo] {} dev {} murió sin reportar: {}",
            self.ticket, self.sesion, self.error
        )
    }
}

fn texto(e: &Value, k: &str) -> String {
    e.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

/// Epoch of a record's own stamp (`ts` first, then the receipt's
/// `created`): launch time on a working record, close time on a closed
/// one when read from its frozen line.
fn instante(e: &Value) -> Option<f64> {
    relay_engine::reglas::epoch(e.get("ts"))
        .or_else(|| relay_engine::reglas::epoch(e.get("created")))
}

/// Whether `e` closed integrated: its receipt already reached `Cerrado`
/// (the same reading [`en_trabajo`] reverses), the state the board
/// trusts as «ticket integrado».
fn cerrado_integrado(e: &Value) -> bool {
    let status = e.get("status").and_then(Value::as_str).unwrap_or("");
    let sufijo = e.get("_sufijo").and_then(Value::as_str).unwrap_or("");
    Estado::desde_legacy(status, sufijo) == Ok(Estado::Cerrado)
}

/// Start of `e`: the event store's newest attempt-start stamp when the
/// base is present, else the record's own stamp.
fn inicio_de(base: Option<&rusqlite::Connection>, e: &Value) -> Option<f64> {
    let desde_eventos = base
        .and_then(|b| {
            let id = e.get("id").and_then(Value::as_str)?;
            relay_log::ultimo_inicio_intento(b, id)
        })
        .and_then(|s| relay_engine::reglas::epoch(Some(&Value::String(s))));
    desde_eventos.or_else(|| instante(e))
}

/// Close of `e`: the event store's newest `Cerrado` stamp when the base
/// is present, else the record's own stamp.
fn cierre_de(base: Option<&rusqlite::Connection>, e: &Value) -> Option<f64> {
    let desde_eventos = base
        .and_then(|b| {
            let id = e.get("id").and_then(Value::as_str)?;
            relay_log::ultimo_cierre(b, id)
        })
        .and_then(|s| relay_engine::reglas::epoch(Some(&Value::String(s))));
    desde_eventos.or_else(|| instante(e))
}

/// Whether another order of the same ticket closed integrated after `e`
/// (at `pos_e`) launched: the twin that finished makes this death notice
/// a false positive. A ticket closed before this launch and relaunched
/// is not suppressed. Stamps rule when both read; the records' order in
/// the reading stands in only when a stamp is missing.
fn gemelo_cerrado_despues(
    base: Option<&rusqlite::Connection>,
    registros: &[Value],
    pos_e: usize,
    e: &Value,
) -> bool {
    let ticket = texto(e, "ticket");
    if ticket.is_empty() {
        return false;
    }
    let id_e = texto(e, "id");
    let inicio = inicio_de(base, e);
    registros.iter().enumerate().any(|(pos_o, o)| {
        if pos_o == pos_e
            || texto(o, "id") == id_e
            || texto(o, "ticket") != ticket
            || revisores::es_entrada(o)
            || !cerrado_integrado(o)
        {
            return false;
        }
        match (inicio, cierre_de(base, o)) {
            (Some(inicio), Some(cierre)) => cierre > inicio,
            _ => pos_o > pos_e,
        }
    })
}

/// Whether the receipt still stands in the working phase: the request state
/// machine reads its `status` (a delivered, discarded, closed, superseded or
/// otherwise finished receipt is not a live dev). A status the machine does
/// not know keeps the old behavior unless the receipt owner already calls it
/// final; a record without status keeps it too.
fn en_trabajo(e: &Value) -> bool {
    let status = e.get("status").and_then(Value::as_str).unwrap_or("");
    let sufijo = e.get("_sufijo").and_then(Value::as_str).unwrap_or("");
    match Estado::desde_legacy(status, sufijo) {
        Ok(estado) => estado == Estado::Trabajando,
        Err(_) => !relay_log::consultas::es_final(status),
    }
}

/// Sessions of the launch records whose last turn failed or was
/// interrupted and were not reaped yet.
///
/// FUENTE-UNICA-S6: the records come from [`relay_log::lanzamientos_todos`]
/// (table row overlaid on the frozen log line per id), so launches the
/// retired log append never saw still surface. The 256 KB tail cap died
/// with the frozen log: it bounded the parse of a file that no longer
/// grows. `fallida` is the harness question. Every reaped session is added
/// to `.failed`, so a death is reported once.
///
/// Only a live dev is reaped: a receipt already out of the working phase
/// (delivered, discarded, closed, superseded, ...) or a review round's
/// receipt never produces the notice. The discard already reports its own
/// stop, and a delivered request needs no death notice. Nor does a dev
/// whose ticket another order closed integrated after this one launched
/// (see [`gemelo_cerrado_despues`]); a ticket closed before the launch
/// and relaunched still does.
pub fn muertos(root: &Path, fallida: &dyn Fn(&str) -> Option<String>) -> Vec<Muerto> {
    let q = qdir(root);
    let registros = relay_log::launches_at(root);
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root));
    let marca = q.join(FALLIDAS);
    let mut vistas: BTreeSet<String> = std::fs::read_to_string(&marca)
        .unwrap_or_default()
        .lines()
        .map(|l| l.trim().to_string())
        .collect();
    let mut out = Vec::new();
    for (pos, e) in registros.iter().enumerate() {
        if revisores::es_entrada(e) || !en_trabajo(e) {
            continue;
        }
        let Some(sesion) = e
            .get("session")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if vistas.contains(sesion) {
            continue;
        }
        if let Some(error) = fallida(sesion) {
            vistas.insert(sesion.to_string());
            // A twin of the same ticket closed integrated after this
            // launch: the ticket is already done, so no death notice.
            // A ticket closed before this launch (and relaunched) still
            // notices.
            if gemelo_cerrado_despues(base.as_ref(), &registros, pos, e) {
                continue;
            }
            let id = texto(e, "id");
            let mut ticket = texto(e, "ticket");
            if ticket.is_empty() {
                // No absent data is ever written as «None»: without a
                // ticket the notice names the order id.
                ticket.clone_from(&id);
            }
            out.push(Muerto {
                id,
                ticket,
                sesion: sesion.to_string(),
                error,
            });
        }
    }
    if !out.is_empty() {
        let cuerpo: String = vistas.iter().map(|s| format!("{s}\n")).collect();
        let _ = std::fs::write(&marca, cuerpo);
    }
    out
}

/// Reaps every dev `fallida` names: its order falls (`sin_entrega`) and the
/// supervisor hears it once, with the harness's own error. The one place a
/// dead dev is acted on, for its two readers: the launcher pass, which asks
/// the session store, and `relay borde --fallo`, where the harness says it
/// the moment the turn fails. Returns who was reaped.
pub fn cosechar(
    root: &Path,
    relay: Option<&Path>,
    fallida: &dyn Fn(&str) -> Option<String>,
) -> Vec<Muerto> {
    let caidos = muertos(root, fallida);
    for m in &caidos {
        // The store refuses a fall without its reason; the order would stay
        // working while the notice says it died.
        let cambio = Cambio {
            a: Some("sin_entrega".into()),
            datos: [("motivo".to_string(), Value::from(m.error.as_str()))]
                .into_iter()
                .collect(),
            ..Cambio::default()
        };
        if let Err(e) = recibo_escritor::actualizar(root, &m.id, &cambio, "lanzador") {
            eprintln!("[aviso] reap: {} did not fall ({e})", m.id);
        }
        let texto = m.aviso();
        let envio = relay_avisos::envio::Envio {
            clase: Muerto::CLASE,
            remitente: "lanzador",
            texto: &texto,
            ticket: Some(m.ticket.as_str()).filter(|t| !t.is_empty()),
            ..relay_avisos::envio::Envio::default()
        };
        let entorno = relay_engine::avisos_real::EntornoReal {
            root: root.to_path_buf(),
            relay: relay.map(Path::to_path_buf),
        };
        let _ = relay_avisos::envio::enviar(root, &envio, &entorno);
    }
    caidos
}
