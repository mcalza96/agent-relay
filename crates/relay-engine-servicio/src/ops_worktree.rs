//! `worktree.clasificar` and `worktree.retiro` ops, plus the worktree
//! family's config reads: mailboxes, all resolved from disk.
//!
//! Split from [`relay_engine_base::ops`] by the 400-line cap: the bridge runs the `git`
//! reads, the decision lives here so unit tests answer without processes.
#![forbid(unsafe_code)]

use relay_config::{proyecto, resolver_base, roles, ProyectoConfig};
use std::collections::BTreeMap;
use std::path::Path;

fn primera_linea(texto: &str) -> String {
    texto.lines().next().unwrap_or("").trim().to_string()
}

/// The live config (roles + topes) governing `base`; `Err` is its recipe.
pub fn config_vigente(base: &Path) -> Result<ProyectoConfig, String> {
    let dir = resolver_base(base);
    proyecto::leer(&dir).map_err(|e| primera_linea(&e.to_string()))
}

/// `worktree.buzones` as a direct call: the mailboxes ({rol → buzon})
/// under the config governing `base`. Fail-closed: a broken config is
/// `Err(recipe)`.
pub fn buzones(base: &Path) -> Result<BTreeMap<String, String>, String> {
    let config = config_vigente(base)?;
    let mapa = relay_config::roles_efectivos(&config);
    let mut buzones = BTreeMap::new();
    let mut roles_vec: Vec<&str> = mapa.keys().map(String::as_str).collect();
    roles_vec.extend(relay_engine_base::firmar::ROLES);
    roles_vec.sort();
    roles_vec.dedup();
    for rol in roles_vec {
        if let Some(buzon) = roles::buzon_de_rol(&mapa, rol) {
            buzones.insert(rol.to_string(), buzon.to_string());
        }
    }
    Ok(buzones)
}
