//! The one automatic merge point (RUST-66 B): ports
//! `approvals.merge_si_cumple` and `state.linea_del_pedido`. `revisar ok`,
//! `registrar-pr` and the signature that completes the policy all merge
//! over the same sha: the registered `pr_head`. Without requests, head or a
//! met policy it does nothing.

use crate::firma_nativa::{self, Juicio};
use crate::merge_encolar::{encolar_merge, Encargo, Salida};
use crate::merge_previo::Previo;
use crate::proyeccion::recibos::leer_registro;
use relay_core::GitHub;
use relay_git::arbol::Git;
use relay_request::recibos;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

/// The request's line: the receipt rules, the single launch record fills
/// the gap; `None` without one (never an error).
#[must_use]
pub fn linea_del_pedido(root: &Path, request_id: &str) -> Option<String> {
    let s = |v: &Value| {
        v.get("linea")
            .and_then(Value::as_str)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
    };
    if let Some(l) = recibos::leer_recibos(root).get(request_id).and_then(s) {
        return Some(l);
    }
    let hallados: Vec<Value> = leer_registro(root)
        .into_iter()
        .filter(|e| e.get("id").and_then(Value::as_str) == Some(request_id))
        .collect();
    match hallados.as_slice() {
        [uno] => s(uno),
        _ => None,
    }
}

/// What the automatic merge reads.
pub struct Auto<'a> {
    pub root: &'a Path,
    pub pr: u64,
    /// A signer's sha: another sha than the registered head is dropped.
    pub sha: Option<&'a str>,
    pub git: &'a dyn Git,
    pub forja: &'a dyn GitHub,
    pub relay: &'a Path,
}

/// Outcome, as Python's `estado`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resultado {
    Encolado(String),
    Rechazado(String),
    /// `merge-pendiente` with the notice of what is missing.
    Pendiente(String),
}

fn texto<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// `None` when there is nothing to merge; else the outcome.
pub fn merge_si_cumple(a: &Auto) -> Result<Option<Resultado>, String> {
    let Ok(Some(head)) = recibos::head_registrado(a.root, a.pr) else {
        return Ok(None);
    };
    if a.sha.is_some_and(|s| s != head) {
        let corto = |s: &str| s.chars().take(12).collect::<String>();
        eprintln!(
            "merge_si_cumple: PR #{}: el sha {} no es el head registrado {}; no se encola",
            a.pr,
            corto(a.sha.unwrap_or_default()),
            corto(&head)
        );
        return Ok(None);
    }
    let pedidos = recibos::pedidos_de_pr(a.root, a.pr);
    let Some(primero) = pedidos.first() else {
        return Ok(None);
    };
    let lanzamientos: Vec<Value> = leer_registro(a.root)
        .into_iter()
        .filter(|e| texto(e, "project").is_some())
        .collect();
    let proyectos: BTreeSet<&str> = lanzamientos
        .iter()
        .filter_map(|e| texto(e, "project"))
        .collect();
    let [project] = proyectos.into_iter().collect::<Vec<_>>()[..] else {
        return Ok(None);
    };
    let project = Path::new(project);
    let gestion = a.root.parent().unwrap_or(a.root);
    let ui = firma_nativa::ui_de_pr(a.root, a.pr, a.git)? != Some(false);
    let juicio = Juicio {
        project,
        root: a.root,
        gestion,
        pr: a.pr,
        sha: &head,
        ui: Some(ui),
        git: a.git,
    };
    if firma_nativa::juzgar(&juicio).is_err() {
        let aviso = firma_nativa::motivo_pendiente(&juicio)
            .unwrap_or_else(|| "política sin cumplir".to_string());
        return Ok(Some(Resultado::Pendiente(aviso)));
    }
    let datos = recibos::leer_recibos(a.root)
        .remove(primero)
        .unwrap_or(Value::Null);
    let lanzamiento = lanzamientos
        .iter()
        .rev()
        .find(|e| texto(e, "id") == Some(primero.as_str()))
        .cloned()
        .unwrap_or(Value::Null);
    let ticket = texto(&lanzamiento, "ticket")
        .or_else(|| texto(&datos, "ticket"))
        .map(str::to_string);
    let pm = texto(&lanzamiento, "pm").map(str::to_string);
    let lineas: BTreeSet<Option<String>> = pedidos
        .iter()
        .map(|i| linea_del_pedido(a.root, i))
        .collect();
    let linea = match lineas.into_iter().collect::<Vec<_>>().as_slice() {
        [Some(l)] => Some(l.clone()),
        _ => None,
    };
    let encargo = Encargo {
        previo: Previo {
            project,
            root: a.root,
            gestion,
            pr: a.pr,
            head: Some(&head),
            candados_ok: None,
            merge_auto: true,
            linea: linea.as_deref(),
            git: a.git,
            forja: a.forja,
        },
        ticket: ticket.as_deref(),
        pm: pm.as_deref(),
        request_id: if linea.is_some() {
            None
        } else {
            Some(primero.as_str())
        },
        sin_rojo: None,
        relay: a.relay,
    };
    Ok(Some(match encolar_merge(&encargo)? {
        Salida::Encolado(id) => Resultado::Encolado(id),
        Salida::Rechazado(m) => Resultado::Rechazado(m),
    }))
}
