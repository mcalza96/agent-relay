//! PR preview wait (PREVIEW-LISTA-AVISA): tell the PO when the PR preview
//! is ready, over GitHub statuses only, with no provider credentials.
//!
//! Registration stores `preview_wait = {sha, since, ultimo}` when
//! `deploy::estado` reports pending (see [`espera_para`]). Each daemon drain
//! pass (`daemon::tick`, next to `trabados_pase`) runs [`pasar`]: for every
//! receipt with a wait whose PR is still open on the same head, it polls
//! `deploy::estado` at most every [`CADENCE_S`] seconds, sends ONE
//! `[encargo]` to the PO mailbox when the preview deploys or fails (with the
//! status `target_url`), then clears the wait. A new head replaces the wait
//! silently, a closed or merged PR clears it silently, and no deploy after
//! [`WAIT_CAP_S`] sends one `[bloqueo]` to the PO. The tick clock (`ahora`)
//! is injected: tests run the whole wait simulated.

#![forbid(unsafe_code)]

use std::path::Path;

use relay_core::GitHub;
use relay_request::{deploy, recibo_escritor, recibo_escritor::Cambio};
use serde_json::{json, Value};

/// Smallest gap between two deploy polls of one PR, in seconds.
pub const CADENCE_S: i64 = 60;

/// Longest a wait lives before one `[bloqueo]` goes to the PO, in seconds.
pub const WAIT_CAP_S: i64 = 2 * 3600;

/// Whether a deploy state opens a preview wait.
#[must_use]
pub fn pendiente(estado: &Value) -> bool {
    estado.get("estado").and_then(Value::as_str) == Some("pendiente")
}

/// The wait to store at registration for `sha`, or `None` when the deploy
/// state needs no wait (anything but pending).
#[must_use]
pub fn espera_para(sha: &str, estado: &Value, ahora: i64) -> Option<Value> {
    pendiente(estado).then(|| json!({"sha": sha, "since": ahora, "ultimo": ahora}))
}

/// Head of the still-open PR, or `None` when the PR is closed or merged.
/// `Err` keeps the wait: a forge failure is never a state change.
fn cabeza_abierta(forja: &dyn GitHub, proyecto: &str, pr: u64) -> Result<Option<String>, String> {
    let repo = forja
        .repo_visto(proyecto)
        .or_else(|_| forja.nombre_forja(proyecto))?;
    let crudo = forja.api(proyecto, &format!("repos/{repo}/pulls/{pr}"))?;
    let v: Value =
        serde_json::from_str(&crudo).map_err(|_| "respuesta de PR inválida".to_string())?;
    let cerrada = v.get("state").and_then(Value::as_str) == Some("closed")
        || v.get("merged").and_then(Value::as_bool) == Some(true)
        || v.get("merged_at").is_some_and(|m| !m.is_null());
    if cerrada {
        return Ok(None);
    }
    let head = v
        .get("head")
        .and_then(|h| h.get("sha"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if head.is_empty() {
        return Err("PR sin head verificable".to_string());
    }
    Ok(Some(head.to_string()))
}

/// Best-effort receipt patch: sets `preview_wait` to `espera` (`None`
/// removes it). `false` keeps the wait: the photo moved under us or the
/// receipt already turned terminal.
fn guardar(raiz: &Path, id: &str, foto: &Value, espera: Option<Value>) -> bool {
    let mut datos = serde_json::Map::new();
    let mut quitar = Vec::new();
    match espera {
        Some(e) => {
            datos.insert("preview_wait".to_string(), e);
        }
        None => quitar.push("preview_wait".to_string()),
    }
    let cambio = Cambio {
        datos,
        quitar,
        esperado: Some(foto.clone()),
        ..Cambio::default()
    };
    recibo_escritor::actualizar(raiz, id, &cambio, "motor").is_ok()
}

/// `[encargo]` for a resolved wait: the deploy state plus its preview URL
/// (or its detail when the status carries none), addressed with the PR object.
fn texto_encargo(pr: u64, estado: &Value) -> String {
    let como = estado
        .get("estado")
        .and_then(Value::as_str)
        .unwrap_or("desplegado");
    let url = estado
        .get("target_url")
        .and_then(Value::as_str)
        .unwrap_or("");
    let detalle = estado.get("detalle").and_then(Value::as_str).unwrap_or("");
    let donde = if url.is_empty() { detalle } else { url };
    if donde.is_empty() {
        format!("[encargo] PR #{pr} preview {como} (--objeto pr:{pr})")
    } else {
        format!("[encargo] PR #{pr} preview {como}: {donde} (--objeto pr:{pr})")
    }
}

/// One drain pass over the live receipts of `raiz`; one log line per wait
/// that moves. Notices go to the PO mailbox of each receipt project, once:
/// the wait clears with the notice.
pub fn pasar(
    raiz: &Path,
    ahora: i64,
    cuando: &str,
    forja: &dyn GitHub,
    avisos: &mut dyn crate::daemon::Avisar,
) -> Vec<String> {
    let mut lineas = Vec::new();
    let vivo = raiz.join(".lanzar");
    // FUENTE-UNICA-R3 item 7: the single relay-log enumeration supplies
    // both the path (the live-only filter below) and the raw document —
    // the same photo `guardar` compares against, with no derived `ticket`
    // injected and no per-id re-read.
    let base = relay_engine_base::receipt_base::base(raiz);
    for (id, ruta, datos) in relay_log::receipts_with_paths(base.as_ref(), raiz).unwrap_or_default()
    {
        if ruta.parent() != Some(vivo.as_path()) {
            continue;
        }
        if datos
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(relay_log::consultas::es_final)
        {
            continue;
        }
        let espera = match datos.get("preview_wait") {
            Some(Value::Object(m)) => m.clone(),
            _ => continue,
        };
        let sha = espera
            .get("sha")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let since = espera.get("since").and_then(Value::as_i64).unwrap_or(ahora);
        let ultimo = espera
            .get("ultimo")
            .and_then(Value::as_i64)
            .unwrap_or(since);
        let pr = datos.get("pr").and_then(Value::as_u64).unwrap_or(0);
        let proyecto = datos
            .get("project")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if sha.is_empty() || proyecto.is_empty() || pr == 0 {
            guardar(raiz, &id, &datos, None);
            continue;
        }
        // The deploy poll below runs at most every CADENCE_S seconds, and
        // the head lookup above it costs a GitHub round-trip of its own:
        // within the cadence window the wait is kept untouched with no
        // network at all. A close or a new head then waits one pass (at
        // most CADENCE_S) before it is noticed.
        if ahora - ultimo < CADENCE_S {
            continue;
        }
        let cabeza = match cabeza_abierta(forja, &proyecto, pr) {
            Ok(c) => c,
            Err(_) => continue,
        };
        let Some(cabeza) = cabeza else {
            guardar(raiz, &id, &datos, None);
            lineas.push(format!("preview {id}: PR #{pr} cerrado; espera retirada"));
            continue;
        };
        if cabeza != sha {
            let nueva = json!({"sha": cabeza, "since": ahora, "ultimo": 0});
            if guardar(raiz, &id, &datos, Some(nueva)) {
                lineas.push(format!(
                    "preview {id}: nuevo head en PR #{pr}; espera reiniciada"
                ));
            }
            continue;
        }
        if ahora - since >= WAIT_CAP_S {
            let po = relay_config::po_que_mergea(&proyecto);
            avisos.avisar(
                raiz,
                &po,
                &id,
                Some("preview-lista"),
                &format!("[bloqueo] PR #{pr} sin preview tras 2 h de espera (--objeto pr:{pr})"),
                cuando,
            );
            guardar(raiz, &id, &datos, None);
            lineas.push(format!(
                "preview {id}: tope de espera en PR #{pr}; bloqueo al PO"
            ));
            continue;
        }
        let estado = deploy::estado(forja, &proyecto, &sha);
        match estado.get("estado").and_then(Value::as_str) {
            Some("desplegado" | "fallido" | "bloqueado_cupo") => {
                let po = relay_config::po_que_mergea(&proyecto);
                avisos.avisar(
                    raiz,
                    &po,
                    &id,
                    Some("preview-lista"),
                    &texto_encargo(pr, &estado),
                    cuando,
                );
                guardar(raiz, &id, &datos, None);
                let como = estado.get("estado").and_then(Value::as_str).unwrap_or("?");
                lineas.push(format!("preview {id}: PR #{pr} {como}; aviso al PO"));
            }
            Some("sin_estado") => {
                guardar(raiz, &id, &datos, None);
                lineas.push(format!(
                    "preview {id}: PR #{pr} sin despliegue; espera retirada"
                ));
            }
            _ => {
                let nueva = json!({"sha": sha, "since": since, "ultimo": ahora});
                guardar(raiz, &id, &datos, Some(nueva));
            }
        }
    }
    lineas
}
