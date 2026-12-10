//! MOTOR-REVISAR native: `relay dev_worktree revisar <id> ok|devuelve`
//! writes the PM/PO verdict on the receipt (was `worktree/review.py`).
//! `devuelve` hands back the `status.py marcar … returned` recipe; `ok`
//! retries the auto-merge of the receipt's PR. The decision itself is
//! [`crate::revisar::op_review`].

use crate::avisos_real::buzon_de_rol;
use crate::merge_auto::{merge_si_cumple, Auto, Resultado};
use crate::proyeccion::recibos::leer_registro;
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
    /// `AGENT_RELAY_BUZON` of the reviewer.
    pub por: &'a str,
    pub git: &'a dyn Git,
    pub forja: &'a dyn GitHub,
    pub relay: &'a Path,
}

/// What `revisar` did: the summary row and, for `devuelve`, the recipe.
#[derive(Debug)]
pub struct Hecho {
    pub fila: Value,
    pub marcar: Option<String>,
}

fn recibo(root: &Path, id: &str) -> Option<Value> {
    // A `--retry` launch never projects the file: the native receipt stands
    // in through the single fallback.
    relay_request::recibo_escritor::leer_recibo(root, id)
}

/// `<gestion>/inbox` -> `<gestion>`; any other root as is.
fn gestion_de(root: &Path) -> &Path {
    match (root.file_name(), root.parent()) {
        (Some(n), Some(p)) if n == "inbox" => p,
        _ => root,
    }
}

fn texto<'a>(v: &'a Value, clave: &str) -> Option<&'a str> {
    v.get(clave).and_then(Value::as_str)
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
    let respuesta = crate::revisar::op_review(&json!({
        "id": r.id, "veredicto": r.veredicto, "motivo": r.motivo, "por": r.por,
        "dueno": entry.get("pm"), "po_buzon": po, "es_pm": es_pm,
        "tiene_recibo": datos.is_some(), "commit": actual.get("commit"), "ticket": ticket,
    }))?;
    if let Some(e) = texto(&respuesta, "error") {
        return Err(e.to_string());
    }
    let mut revision = respuesta["revision"].clone();
    revision["fecha"] = json!(relay_gate::delivery::iso_utc(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    ));
    let mut cambio = Map::new();
    cambio.insert("revision".into(), revision.clone());
    let escrito = recibo_escritor::actualizar(
        r.root,
        r.id,
        &Cambio {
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
    if r.veredicto == "devuelve" {
        let marcar = format!(
            "status.py marcar {} {} returned --nota \"{}\"",
            gestion_de(r.root).display(),
            texto(&respuesta, "ticket").unwrap_or_default(),
            texto(&revision, "motivo").unwrap_or_default()
        );
        return Ok(Hecho {
            fila,
            marcar: Some(marcar),
        });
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
            Some(Resultado::Encolado(_)) => json!("merge-encolado"),
            Some(Resultado::Rechazado(m)) => json!({"estado": "merge-rechazado", "motivo": m}),
            Some(Resultado::Pendiente(_)) => json!("merge-pendiente"),
            None => Value::Null,
        };
    }
    Ok(Hecho { fila, marcar: None })
}
