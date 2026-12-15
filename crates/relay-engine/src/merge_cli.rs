//! `relay dev_worktree mergear <root> (--pedido ID | --pr N)` native (was
//! `approvals._mergear_encolado`/`_encolar_cli`): resolves the request or
//! the line of the PR and queues the merge over the registered head. The
//! queue worker completes it with its turn; the precheck's refusal is an
//! error here.

use crate::lanzamiento::entrada;
use crate::merge_auto::linea_del_pedido;
use crate::merge_encolar::{encolar_merge, Encargo, Salida};
use crate::merge_previo::Previo;
use relay_core::GitHub;
use relay_git::arbol::Git;
use relay_request::recibos;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::Path;

pub const MSJ_SIN_ROJO_CON_PEDIDO: &str =
    "--sin-rojo solo vale en el retoque del PO (mergear --pr \
     sin pedido registrado); en el camino registrado el gate ya corrió en registrar-pr";

pub struct Mergear<'a> {
    pub root: &'a Path,
    pub pedido: Option<&'a str>,
    pub pr: Option<u64>,
    pub candados_ok: Option<&'a str>,
    pub sin_rojo: Option<&'a str>,
    pub head: Option<&'a str>,
    pub merge_auto: bool,
    pub git: &'a dyn Git,
    pub forja: &'a dyn GitHub,
    pub relay: &'a Path,
}

fn texto<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// The request and line to merge: an explicit request, the PR's single
/// line, or the PR's single request.
fn resolver(m: &Mergear) -> Result<(String, Option<String>), String> {
    if let Some(id) = m.pedido {
        return Ok((id.to_string(), None));
    }
    let pr = m.pr.ok_or("indica --pedido o --pr")?;
    let hallados = recibos::pedidos_de_pr(m.root, pr);
    if hallados.is_empty() {
        return Err(format!(
            "PR #{pr} sin pedido: no hay retoque propio; crea el pedido con un PM"
        ));
    }
    let lineas: BTreeSet<Option<String>> = hallados
        .iter()
        .map(|i| linea_del_pedido(m.root, i))
        .collect();
    if let [Some(l)] = lineas.iter().collect::<Vec<_>>()[..] {
        return Ok((hallados[0].clone(), Some(l.clone())));
    }
    match hallados.as_slice() {
        [uno] => Ok((uno.clone(), None)),
        _ => Err(format!(
            "PR #{pr}: {} entregas pendientes lo registran; usa --pedido",
            hallados.len()
        )),
    }
}

pub fn mergear(m: &Mergear) -> Result<Value, String> {
    let (id, linea) = resolver(m)?;
    if linea.is_none() && m.sin_rojo.is_some_and(|s| !s.trim().is_empty()) {
        return Err(MSJ_SIN_ROJO_CON_PEDIDO.to_string());
    }
    let entry = entrada(m.root, &id, m.git)?;
    let pr = match m.pr {
        Some(pr) => pr,
        None => crate::receipt_base::show(m.root, &id)
            .and_then(|d| d.get("pr").cloned())
            .and_then(|v| v.as_u64())
            .ok_or_else(|| format!("{id}: sin PR registrada; corre registrar-pr"))?,
    };
    let head = match m.head {
        Some(h) => h.to_string(),
        None => crate::receipt_base::head_registrado(m.root, pr)?
            .ok_or_else(|| format!("PR #{pr}: sin head registrado; repite registrar-pr"))?,
    };
    let project = Path::new(texto(&entry, "project").unwrap_or_default());
    let encargo = Encargo {
        previo: Previo {
            project,
            root: m.root,
            gestion: m.root.parent().unwrap_or(m.root),
            pr,
            head: Some(&head),
            candados_ok: m.candados_ok,
            merge_auto: m.merge_auto,
            linea: linea.as_deref(),
            git: m.git,
            forja: m.forja,
        },
        ticket: texto(&entry, "ticket"),
        pm: texto(&entry, "pm"),
        request_id: if linea.is_some() {
            None
        } else {
            Some(id.as_str())
        },
        sin_rojo: None,
        relay: m.relay,
    };
    match encolar_merge(&encargo)? {
        Salida::Encolado(g) => Ok(json!({"estado": "merge-encolado", "gate_pedido": g})),
        Salida::Rechazado(motivo) => Err(motivo),
    }
}
