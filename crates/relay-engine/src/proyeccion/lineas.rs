//! Open line records (event-store rows, FUENTE-UNICA-S8) and their git
//! liveness.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::diffs::Diffs;

/// Open line records: (name, pm, project, branch, base, active).
pub struct LineaAbierta {
    pub nombre: String,
    pub pm: String,
    pub proyecto: String,
    pub rama: String,
    pub base: Option<String>,
    pub activa: bool,
}

/// Open line records with the `_linea_en_main` verdict via git.
/// Records come from `eventos.db` (FUENTE-UNICA-S8), with frozen
/// `.lineas/*.json` records of lines opened before the cut as fallback.
pub fn leer_lineas<D: Diffs>(root: &Path, diffs: &D) -> Vec<LineaAbierta> {
    let mut lineas = Vec::new();
    let registros = relay_log::lineas_todas(
        relay_log::lineas::connection_for(root).as_ref(),
        root,
    );
    for datos in registros {
        let nombre = datos.get("linea").and_then(|v| v.as_str()).unwrap_or("");
        let proyecto = datos.get("project").and_then(|v| v.as_str()).unwrap_or("");
        let rama = datos.get("branch").and_then(|v| v.as_str()).unwrap_or("");
        let pm = datos.get("pm").and_then(|v| v.as_str()).unwrap_or("");
        if nombre.is_empty() {
            continue;
        }
        let base = datos
            .get("base")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let activa =
            relay_request::lineas::linea_activa(proyecto, rama, base.as_deref(), &PorDiffs(diffs));
        lineas.push(LineaAbierta {
            nombre: nombre.to_string(),
            pm: pm.to_string(),
            proyecto: proyecto.to_string(),
            rama: rama.to_string(),
            base,
            activa,
        });
    }
    lineas
}

/// `Diffs` seen as the git a line's liveness needs.
struct PorDiffs<'a, D: Diffs>(&'a D);

impl<D: Diffs> relay_request::lineas::GitLinea for PorDiffs<'_, D> {
    fn revision(&self, repo: &str, rev: &str) -> Option<String> {
        self.0.revision(repo, rev)
    }
    fn is_ancestor(&self, repo: &str, head: &str, main: &str) -> bool {
        self.0.is_ancestor(repo, head, main)
    }
    fn principal(&self, repo: &str) -> Option<String> {
        self.0.principal(repo)
    }
}

/// Managed mailboxes: `PM-*` files plus session keys.
pub(crate) fn buzones_gestionados(root: &Path, sesiones: &BTreeMap<String, String>) -> Vec<String> {
    let mut pms = BTreeSet::new();
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.filter_map(|e| e.ok()) {
            let nombre = e.file_name().to_string_lossy().into_owned();
            if let Some(base) = nombre.strip_suffix(".md") {
                if base.starts_with("PM-") || sesiones.contains_key(base) {
                    pms.insert(base.to_string());
                }
            }
        }
    }
    pms.extend(sesiones.keys().cloned());
    pms.into_iter().collect()
}

/// `.pm-sessions.json`: mailbox → session id.
pub(crate) fn leer_sesiones(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let texto = match std::fs::read_to_string(root.join(".pm-sessions.json")) {
        Ok(t) => t,
        Err(_) => return out,
    };
    if let Ok(serde_json::Value::Object(mapa)) = serde_json::from_str::<serde_json::Value>(&texto) {
        for (k, v) in mapa {
            if let Some(s) = v.get("id").and_then(|v| v.as_str()) {
                out.insert(k, s.to_string());
            } else if let Some(s) = v.as_str() {
                out.insert(k, s.to_string());
            }
        }
    }
    out
}
