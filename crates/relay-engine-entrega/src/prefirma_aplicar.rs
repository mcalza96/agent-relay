//! The `registrar-pr` presign hook (RUST-66 B): ports `prefirma.aplicar`,
//! `routing.marca_prefirma`, `texto_con_prefirma` and `devolucion_prefirma`.

use relay_avisos::envio::{enviar, Entorno, Envio};
use relay_core::ids::PedidoId;
use relay_core::json::texto_lleno;
use relay_git::arbol::Git;
use relay_request::recibo_escritor::{self, Cambio};
use relay_rules::presign::Salida;
use serde_json::{json, Map, Value};
use std::path::Path;

/// The single spelling of the mark: [`marca`] (a fresh salida) and
/// [`marca_de_recibo`] (rebuilt from a receipt) never drift apart.
fn formatear(avisos: usize) -> String {
    if avisos == 0 {
        "prefirma: ok".to_string()
    } else {
        format!("prefirma: ok, {avisos} avisos")
    }
}

/// What the presign answered for a PR it does not return.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Presign {
    Checked(Salida),
    /// Git could not answer: the motive. Neither an approval nor a return.
    Unverified(String),
}

/// The ONLY mark that fits the mailbox (M-92207); details go to the receipt.
/// Without a real check (nothing found, nothing detailed) there is no mark.
pub fn marca(p: &Presign) -> Option<String> {
    let s = match p {
        Presign::Checked(s) => s,
        // One short line: the notice has a fixed budget.
        Presign::Unverified(motivo) => {
            let linea = motivo.lines().next().unwrap_or_default();
            let corto: String = linea.chars().take(80).collect();
            return Some(format!("prefirma: not verified ({corto})"));
        }
    };
    if s.detalles.is_empty() && s.avisos.is_empty() && s.devoluciones.is_empty() {
        return None;
    }
    Some(formatear(s.avisos.len()))
}

fn head_de_data(data: &Value) -> &str {
    texto_lleno(data, "pr_head")
        .or_else(|| texto_lleno(data, "commit"))
        .unwrap_or("")
}

/// Whether `data`'s receipt already records that `head` was returned by the
/// presign (`prefirma: {devuelta: <head>}`): that head must never run the
/// presign — nor resend its return — again.
#[must_use]
pub fn devuelta_para_head(data: &Value, head: &str) -> bool {
    !head.is_empty()
        && data
            .get("prefirma")
            .and_then(|p| p.get("devuelta"))
            .and_then(Value::as_str)
            == Some(head)
}

/// The mark stored on a receipt by [`aplicar`], rebuilt: `None` when it kept
/// none. The delayed signature request reuses it instead of running the
/// presign a second time. A returned head (`prefirma.devuelta`) is not a
/// checked head: it carries no mark either, nor does a record of another
/// head (a push moves `pr_head` without a presign).
#[must_use]
pub fn marca_de_recibo(data: &Value) -> Option<String> {
    let p = data.get("prefirma")?;
    let head = head_de_data(data);
    if p.get("devuelta").is_some() || texto_lleno(p, "head") != Some(head) {
        return None;
    }
    let avisos = p
        .get("avisos")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    Some(formatear(avisos))
}

/// The PR returns to the supervisor with the literal finding.
/// It opens an obligation on `pr:<repo>#<N>@<head>` (PR-AVISO-OBLIGACION):
/// the ack never closes it, a new registered head, the merge or the close
/// does.
pub fn devolucion(
    root: &Path,
    entry: &Value,
    data: &Value,
    s: &Salida,
    e: &dyn Entorno,
) -> Result<Option<String>, String> {
    if s.devoluciones.is_empty() {
        return Ok(None);
    }
    let pr = data.get("pr").and_then(Value::as_u64);
    let pr_txt = data.get("pr").map_or("None".to_string(), |v| match v {
        Value::String(t) => t.clone(),
        otro => otro.to_string(),
    });
    let texto = format!(
        "[bloqueo] prefirma: la PR #{pr_txt} vuelve al supervisor; {}",
        s.devoluciones.join(" · ")
    );
    let head = texto_lleno(data, "pr_head")
        .or_else(|| texto_lleno(data, "commit"))
        .unwrap_or("");
    let repo = texto_lleno(data, "pr_repo").unwrap_or("");
    let objeto = match (repo, pr.filter(|n| *n > 0)) {
        (r, Some(n)) if !r.is_empty() && !head.is_empty() => {
            format!("pr:{r}#{n}@{head}")
        }
        (_, Some(n)) if !head.is_empty() => format!("pr:{n}@{head}"),
        _ => texto_lleno(data, "objeto").map_or(format!("#{pr_txt}"), str::to_string),
    };
    let pm = texto_lleno(data, "pm").or_else(|| texto_lleno(entry, "pm"));
    let buzon_pm = pm.filter(|p| !p.is_empty());
    let envio = Envio {
        // The text is a `[bloqueo]` escalation: the class the PO mailbox
        // admits, so a PO-bound notice still lands (and opens its
        // commitment below).
        clase: "bloqueo",
        remitente: "registrar-pr",
        texto: &texto,
        ticket: texto_lleno(entry, "id"),
        pr,
        pm: buzon_pm,
        objeto: Some(&objeto),
        head: if head.is_empty() { None } else { Some(head) },
        hecho: None,
    };
    let mid = enviar(root, &envio, e)?;
    if let (Some(buzon), Some(id)) = (buzon_pm, mid) {
        if relay_log::compromiso::objeto_valido(&objeto) {
            let base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
            // COMPROMISO C4: through the single ensure point, with the
            // returned-PR notice as the alarm fact `siguiente` replays.
            let facts = relay_avisos::siguiente::Hechos {
                alarm: Some(texto.clone()),
                ..Default::default()
            };
            let cuando = e.cuando();
            relay_avisos::compromiso::asegurar_compromiso(
                &base,
                &relay_avisos::compromiso::EnsureRequest {
                    holder: buzon,
                    message_id: &id,
                    sender: "registrar-pr",
                    when: &cuando,
                    object: &objeto,
                    origin: "prefirma",
                    facts: &facts,
                },
            )
            .map_err(|e| e.to_string())?;
        }
    }
    Ok(None)
}

/// Runs the presign, records details and notices on the receipt (when it
/// exists) and, with findings that return the PR, sends it back to the
/// supervisor and answers `None`: the ready-to-sign notice is not emitted and the receipt
/// keeps no presign mark of approval, so the delayed signature request
/// cannot mistake the returned PR for a checked one. The return leaves a
/// per-head record (`prefirma: {devuelta: <head>}`) instead, so a later
/// tick over the same head skips the presign and the return entirely
/// instead of repeating both. When git could not answer it leaves no record
/// and drops the one of an earlier head, so a delayed request checks again.
pub fn aplicar(
    root: &Path,
    entry: &Value,
    data: &Value,
    git: &dyn Git,
    e: &dyn Entorno,
) -> Result<Option<Presign>, String> {
    let head = head_de_data(data);
    // Already returned for this head (the caller's data or the live
    // receipt): do not run the presign again, do not resend the return,
    // and write no new receipt event.
    if devuelta_para_head(data, head) {
        return Ok(None);
    }
    if let Some(id) = texto_lleno(entry, "id") {
        if PedidoId::nuevo(id).is_ok() {
            if let Some(recibo) = relay_engine_base::receipt_base::show(root, id) {
                if devuelta_para_head(&recibo, head) {
                    return Ok(None);
                }
            }
        }
    }
    let s = match relay_engine::prefirma::prefirma_de_pr(git, entry, data) {
        Ok(s) => s,
        Err(motivo) => {
            eprintln!("prefirma: not verified: {motivo}");
            if let Some(id) = texto_lleno(entry, "id") {
                PedidoId::nuevo(id).map_err(|x| format!("id inválido ({x})"))?;
                if relay_engine_base::receipt_base::show(root, id)
                    .is_some_and(|r| r.get("prefirma").is_some())
                {
                    let cambio = Cambio {
                        quitar: vec!["prefirma".to_string()],
                        ..Cambio::default()
                    };
                    recibo_escritor::actualizar(root, id, &cambio, "registrar-pr")?;
                }
            }
            return Ok(Some(Presign::Unverified(motivo)));
        }
    };
    if !s.devoluciones.is_empty() {
        devolucion(root, entry, data, &s, e)?;
        // Replace any mark stamped by an earlier head (`vigente.extend`
        // in the receipt writer keeps keys nobody removes) with the
        // per-head return record, so `marca_de_recibo` yields no mark
        // and the next tick skips this head. Without a head there is no
        // record to key on: remove the key, and only if one is present.
        if let Some(id) = texto_lleno(entry, "id") {
            PedidoId::nuevo(id).map_err(|x| format!("id inválido ({x})"))?;
            if relay_engine_base::receipt_base::estado_fila(root, id).is_some() {
                let vigente = relay_engine_base::receipt_base::show(root, id);
                let ya_devuelta = vigente
                    .as_ref()
                    .is_some_and(|r| devuelta_para_head(r, head));
                if !ya_devuelta {
                    let cambio = if head.is_empty() {
                        vigente
                            .as_ref()
                            .is_some_and(|r| r.get("prefirma").is_some())
                            .then(|| Cambio {
                                quitar: vec!["prefirma".to_string()],
                                ..Cambio::default()
                            })
                    } else {
                        let mut datos = Map::new();
                        datos.insert("prefirma".into(), json!({"devuelta": head}));
                        Some(Cambio {
                            datos,
                            ..Cambio::default()
                        })
                    };
                    if let Some(cambio) = cambio {
                        recibo_escritor::actualizar(root, id, &cambio, "registrar-pr")?;
                    }
                }
            }
        }
        return Ok(None);
    }
    if !(s.detalles.is_empty() && s.avisos.is_empty()) {
        if let Some(id) = texto_lleno(entry, "id") {
            PedidoId::nuevo(id).map_err(|x| format!("id inválido ({x})"))?;
            if relay_engine_base::receipt_base::estado_fila(root, id).is_some() {
                let mut datos = Map::new();
                datos.insert(
                    "prefirma".into(),
                    json!({"head": head, "detalles": s.detalles, "avisos": s.avisos}),
                );
                let cambio = Cambio {
                    datos,
                    ..Cambio::default()
                };
                recibo_escritor::actualizar(root, id, &cambio, "registrar-pr")?;
            }
        }
    }
    Ok(Some(Presign::Checked(s)))
}
