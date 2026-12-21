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

/// The ONLY mark that fits the mailbox (M-92207); details go to the receipt.
/// Without a real check (nothing found, nothing detailed) there is no mark.
pub fn marca(s: &Salida) -> Option<String> {
    if s.detalles.is_empty() && s.avisos.is_empty() && s.devoluciones.is_empty() {
        return None;
    }
    Some(formatear(s.avisos.len()))
}

/// The mark stored on a receipt by [`aplicar`], rebuilt: `None` when it kept
/// none. The delayed signature request reuses it instead of running the
/// presign a second time.
#[must_use]
pub fn marca_de_recibo(data: &Value) -> Option<String> {
    let p = data.get("prefirma")?;
    let avisos = p
        .get("avisos")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    Some(formatear(avisos))
}

/// The PR returns to its PM with the literal finding; never to the PO.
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
        "[bloqueo] prefirma: la PR #{pr_txt} vuelve al PM; {}",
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
        clase: "tecnico",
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
/// exists) and, with findings that return the PR, sends it back to the PM
/// and answers `None`: the notice to the PO is not emitted and the receipt
/// keeps no presign mark, so the delayed signature request cannot mistake
/// the returned PR for a checked one.
pub fn aplicar(
    root: &Path,
    entry: &Value,
    data: &Value,
    git: &dyn Git,
    e: &dyn Entorno,
) -> Result<Option<Salida>, String> {
    let s = crate::prefirma::prefirma_de_pr(git, entry, data);
    if !s.devoluciones.is_empty() {
        devolucion(root, entry, data, &s, e)?;
        // A mark stamped by an earlier head must not survive the return:
        // `vigente.extend` in the receipt writer keeps keys nobody removes,
        // and `marca_de_recibo` does not look at the head, so without this
        // removal a returned PR would still skip the presign.
        if let Some(id) = texto_lleno(entry, "id") {
            PedidoId::nuevo(id).map_err(|x| format!("id inválido ({x})"))?;
            if crate::receipt_base::estado_fila(root, id).is_some() {
                let cambio = Cambio {
                    quitar: vec!["prefirma".to_string()],
                    ..Cambio::default()
                };
                recibo_escritor::actualizar(root, id, &cambio, "registrar-pr")?;
            }
        }
        return Ok(None);
    }
    if !(s.detalles.is_empty() && s.avisos.is_empty()) {
        if let Some(id) = texto_lleno(entry, "id") {
            PedidoId::nuevo(id).map_err(|x| format!("id inválido ({x})"))?;
            if crate::receipt_base::estado_fila(root, id).is_some() {
                let mut datos = Map::new();
                datos.insert(
                    "prefirma".into(),
                    json!({"detalles": s.detalles, "avisos": s.avisos}),
                );
                let cambio = Cambio {
                    datos,
                    ..Cambio::default()
                };
                recibo_escritor::actualizar(root, id, &cambio, "registrar-pr")?;
            }
        }
    }
    Ok(Some(s))
}
