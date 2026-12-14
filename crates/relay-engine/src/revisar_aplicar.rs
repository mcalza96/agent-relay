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
    /// Closed `--causa` of a `devuelve` (METRICAS-POR-PR); empty for `ok`.
    pub causa: &'a str,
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
    // in through the single table-first reader.
    crate::receipt_base::show(root, id)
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
    let mut cambio = Map::new();
    cambio.insert("revision".into(), revision.clone());
    if r.veredicto == "devuelve" {
        // The closed cause rides on the receipt top level (like `descartar`):
        // `motivo_doc` reads `causa` there, so the typed `Devuelto` event a
        // later supersede derives carries it. The free-text motive stays
        // inside the revision only.
        cambio.insert("causa".into(), json!(r.causa.trim()));
    }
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
            "relay status marcar {} {} returned --nota \"{}\"",
            relay_config::gestion_de(r.root).display(),
            respuesta.ticket.clone().unwrap_or_default(),
            texto(&revision, "motivo").unwrap_or_default()
        );
        fila["causa"] = revision["causa"].clone();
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
