//! RUST-66 step 2: close after a merge and sweep; a failed close of a commit in main stays pending for the motor.
//!
//! The merge is a result, not a message (AVISOS-RESULTADO-A-EVENTO): the
//! `Mergeada`/`Cerrado` events say it and `relay estado` reads them. Only
//! a close that left something to do (the checkout lagged) notifies here;
//! the supervisor's own PR is announced by `cierre::cerrar`, which every
//! merge path reaches.

use crate::cierre::cerrar;
use relay_avisos::envio::{enviar, hecho_merge, Entorno, Envio};
use relay_config::po_de;
use relay_core::json::texto;
use relay_engine::avisos_real::{config_de, EntornoReal};
use relay_git::arbol::GitCli;
use relay_request::alarmas::retirar_rojos_mergeados;
use relay_request::recibo_escritor::{self, Cambio};
use serde_json::{json, Map, Value};
use std::path::Path;

/// The merge being closed.
pub struct Merge<'a> {
    id: &'a str,
    pr: u64,
    sha: &'a str,
    candados_ok: Option<&'a str>,
}

impl<'a> Merge<'a> {
    /// The merge `cerrar_tras_merge --pedido ID --pr N --sha SHA` closes.
    #[must_use]
    pub fn nuevo(id: &'a str, pr: u64, sha: &'a str, candados_ok: Option<&'a str>) -> Self {
        Self {
            id,
            pr,
            sha,
            candados_ok,
        }
    }
}

fn recibo(root: &Path, id: &str) -> Value {
    relay_log::receipts_with_path_at(root)
        .into_iter()
        .find(|(p, _, _)| p == id)
        .map_or(Value::Null, |(_, _, d)| d)
}

/// Sends a `mergear` notice keyed by the merge fact `(pr, head, detalle)`.
fn avisar(root: &Path, base: Envio<'_>, pr: u64, head: &str, detalle: &str) {
    let (hecho, objeto, head) = hecho_merge(pr, head, detalle);
    let (hecho, objeto, head) = (
        Some(hecho.as_str()),
        Some(objeto.as_str()),
        Some(head.as_str()),
    );
    let envio = Envio {
        remitente: "mergear",
        hecho,
        objeto,
        head,
        ..base
    };
    let relay = relay_core::entorno::exe_actual();
    let entorno = EntornoReal {
        root: root.to_path_buf(),
        relay,
    };
    match enviar(root, &envio, &entorno) {
        Ok(Some(mid)) => {
            retirar_rojos_mergeados(root, pr, &mid, &entorno.cuando());
        }
        Ok(None) => {}
        Err(e) => eprintln!("cerrar_tras_merge: aviso no enviado ({e})"),
    }
}

/// Closes `m.id` after its merge in main; notifies only what is left to do.
pub fn cerrar_tras_merge(root: &Path, m: &Merge) -> Result<Value, String> {
    let entry = relay_log::launches_at(root)
        .into_iter()
        .rev()
        .find(|e| texto(e, "id") == m.id)
        .ok_or("el pedido no tiene lanzamiento registrado")?;
    let data = recibo(root, m.id);
    let corto = &m.sha[..m.sha.len().min(12)];
    let result = match cerrar(root, m.id, m.sha, true) {
        Ok(r) => r,
        Err(e) => return pendiente(root, m, &entry, &data, &e),
    };
    // A retry: the close already ran. A superseded receipt is terminal
    // too (`cerrar` now answers Ok over it, CAUSAS-Y-DESCARTE), and its
    // close announces no «integrado» either.
    if matches!(texto(&data, "status"), "closed" | "superseded") {
        return Ok(result);
    }
    let despliegue = result
        .pointer("/despliegue/estado")
        .and_then(Value::as_str)
        .unwrap_or("desconocido");
    let cuerpo = format!(
        "[encargo] {} integrado: PR #{} mergeado en main {corto} (pedido {}); preview apagado, worktree y rama retirados, despliegue {despliegue}. ",
        m.id.split("--").next().unwrap_or(m.id), m.pr, m.id
    );
    integrado(root, m, &entry, &result, &cuerpo, texto(&data, "pr_head"));
    Ok(result)
}

/// After the merge: the PR's unread red notices are retired, and only a
/// lagging checkout earns a notice (to the PM, or to the PO without one).
fn integrado(root: &Path, m: &Merge, entry: &Value, result: &Value, cuerpo: &str, head: &str) {
    let cuando = EntornoReal {
        root: root.to_path_buf(),
        relay: None,
    }
    .cuando();
    let corto = &m.sha[..m.sha.len().min(12)];
    // An own PR's close already told the supervisor, lagging checkout
    // included: one message per merge.
    let Some(aviso) = result
        .get("sin-sincronizar")
        .and_then(Value::as_str)
        .filter(|_| !relay_engine::pedido_propio::es_id_propio(m.id))
    else {
        retirar_rojos_mergeados(root, m.pr, &format!("merge {corto}"), &cuando);
        return;
    };
    let po = po_de(&config_de(root));
    let pm = Some(texto(entry, "pm"))
        .filter(|p| !p.is_empty())
        .unwrap_or(po.as_str());
    let candados = m
        .candados_ok
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(|c| format!("Candados-ok: {c}. "));
    let texto_aviso = format!(
        "{cuerpo}{}Aviso: {aviso}. El tablero deriva el estado de los recibos.",
        candados.unwrap_or_default()
    );
    // The `[encargo]` checkout notice bound for the PO box (no PM on the
    // line) must carry the escalation class the PO mailbox admits, or
    // the PO filter drops it silently; bound for a PM it stays a result.
    let clase = if pm == po.as_str() {
        "bloqueo"
    } else {
        "resultado"
    };
    let envio = Envio {
        clase,
        texto: &texto_aviso,
        pm: Some(pm),
        ..Envio::default()
    };
    avisar(root, envio, m.pr, head, "ok");
}

/// Merge in main with a failed close: pending in the receipt, no notice. The
/// motor retries the close once the merge row leaves the queue and owns the
/// one notice a close that keeps failing earns (CIERRE-UN-DUENO).
fn pendiente(
    root: &Path,
    m: &Merge,
    entry: &Value,
    data: &Value,
    error: &str,
) -> Result<Value, String> {
    let corto = &m.sha[..m.sha.len().min(12)];
    if !relay_git::en_main(&GitCli, Path::new(texto(entry, "project")), m.sha) {
        return Err(format!(
            "merge hecho ({corto}) pero el cierre quedó pendiente: {error}. Cuando se resuelva: relay dev_worktree cerrar {} --pedido {} --integrado {} --sincronizar",
            root.display(), m.id, m.sha));
    }
    let head = Some(texto(data, "pr_head"))
        .filter(|h| !h.is_empty())
        .unwrap_or(texto(data, "commit"));
    let clave = format!("{}:{head}:{}", m.pr, m.sha);
    if let Some(p) = relay_log::receipts_with_path_at(root)
        .into_iter()
        .filter_map(|(_, _, d)| d.get("cierre-pendiente").cloned())
        .find(|p| p.get("hecho").and_then(Value::as_str) == Some(clave.as_str()))
    {
        return Ok(json!({"estado": "ok", "cierre-pendiente": p}));
    }
    let motivo = error.trim();
    let pend = json!({"hecho": clave, "pr": m.pr, "head": head, "main": m.sha, "motivo": motivo});
    let mut datos = Map::new();
    datos.insert("cierre-pendiente".into(), pend.clone());
    recibo_escritor::actualizar(
        root,
        m.id,
        &Cambio {
            datos,
            ..Cambio::default()
        },
        "mergear",
    )?;
    Ok(json!({"estado": "ok", "cierre-pendiente": pend}))
}
