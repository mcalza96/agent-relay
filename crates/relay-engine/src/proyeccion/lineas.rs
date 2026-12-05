//! Open line records (`.lineas/*.json`) and their git liveness.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::diffs::Diffs;
use super::rutas::ruta_relativa;

/// Open line records: (name, pm, project, branch, base, active).
pub struct LineaAbierta {
    pub nombre: String,
    pub pm: String,
    pub proyecto: String,
    pub rama: String,
    pub base: Option<String>,
    pub activa: bool,
}

/// `.lineas/*.json` with the `_linea_en_main` verdict via git.
pub fn leer_lineas<D: Diffs>(root: &Path, diffs: &D) -> Vec<LineaAbierta> {
    let mut lineas = Vec::new();
    let dir = root.join(".lineas");
    let entradas = match std::fs::read_dir(&dir) {
        Ok(rd) => rd,
        Err(_) => return lineas,
    };
    let mut rutas: Vec<PathBuf> = entradas.filter_map(|e| e.ok().map(|e| e.path())).collect();
    rutas.sort();
    for ruta in rutas {
        let datos: serde_json::Value = match std::fs::read_to_string(&ruta)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
        {
            Some(v) => v,
            None => continue,
        };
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
        let activa = linea_activa(proyecto, rama, base.as_deref(), diffs);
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

/// `_linea_en_main is None ⇒ activa`: merged head retires the line.
///
/// A project that cannot be observed declares no retired branches: that is
/// doubt and fail-closes to active, like Python (and like missing git).
pub(crate) fn linea_activa<D: Diffs>(
    proyecto: &str,
    rama: &str,
    base: Option<&str>,
    diffs: &D,
) -> bool {
    if proyecto.is_empty() || rama.is_empty() {
        return true;
    }
    if !std::path::Path::new(proyecto).is_dir() {
        return true;
    }
    let Some(head) = diffs.revision(proyecto, rama) else {
        return false;
    };
    if head.is_empty() {
        return false;
    }
    if let Some(b) = base {
        if !b.is_empty() && head == b {
            return true;
        }
    }
    let Some(main) = diffs.principal(proyecto) else {
        return true;
    };
    if main.is_empty() {
        return true;
    }
    !diffs.ancestro(proyecto, &head, &main)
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

/// Files the line already changed (`origin/main...branch`), normalized.
pub(crate) fn diff_linea<D: Diffs>(linea: &LineaAbierta, diffs: &D) -> Vec<String> {
    if linea.proyecto.is_empty() || linea.rama.is_empty() {
        return Vec::new();
    }
    diffs
        .nombres(&linea.proyecto, &format!("origin/main...{}", linea.rama))
        .into_iter()
        .map(|n| ruta_relativa(&n, Path::new(&linea.proyecto)))
        .collect()
}

/// Files a request already changed (`base...rama` + worktree status).
pub(crate) fn diff_pedido<D: Diffs>(entry: &serde_json::Value, diffs: &D) -> Vec<String> {
    let mut archivos = Vec::new();
    let repo = entry.get("project").and_then(|v| v.as_str()).unwrap_or("");
    if !repo.is_empty() {
        if let (Some(base), Some(rama)) = (
            entry.get("base").and_then(|v| v.as_str()),
            entry.get("branch").and_then(|v| v.as_str()),
        ) {
            let punta = diffs
                .revision(repo, rama)
                .unwrap_or_else(|| rama.to_string());
            for n in diffs.nombres(repo, &format!("{base}...{punta}")) {
                archivos.push(ruta_relativa(&n, Path::new(repo)));
            }
        }
    }
    if let Some(dir) = entry.get("directory").and_then(|v| v.as_str()) {
        for n in diffs.trabajo(dir) {
            archivos.push(ruta_relativa(&n, Path::new(repo)));
        }
    }
    archivos
}
