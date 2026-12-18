//! Roles para la familia wakeup: `po`, `es_pm`, buzón gestionado, harness y
//! modelo. La base es el primer nivel hacia arriba con config, parando en la
//! raíz git. `None` es "sin base": rigen los defaults. Nada de `std::env`:
//! la base entra por valor.

use relay_config::proyecto::{self, ProyectoConfig};
use relay_config::roles::{self, es_pm};
use std::path::{Path, PathBuf};

/// Marcadores de config.
const MARCADORES: [&str; 3] = [
    ".agent-relay/proyecto.toml",
    ".agent-relay/local.toml",
    ".scrum.toml",
];

/// Nivel cuya config manda para `desde`.
///
/// Si `desde` es archivo se parte de su padre. Se revisa cada nivel antes de
/// parar en la raíz git (o en la raíz del sistema).
fn nivel_config(desde: &Path) -> Option<PathBuf> {
    let mut nivel = if desde.is_file() {
        desde.parent()?.to_path_buf()
    } else {
        desde.to_path_buf()
    };
    loop {
        if MARCADORES.iter().any(|m| nivel.join(m).is_file()) {
            return Some(nivel);
        }
        if nivel.join(".git").exists() || !nivel.pop() {
            return None;
        }
    }
}

/// Config vigente para `base` (`None` = sin base: vacía, rigen defaults).
pub fn leer_para(base: Option<&Path>) -> Result<ProyectoConfig, String> {
    match base.and_then(nivel_config) {
        None => Ok(ProyectoConfig::vacia()),
        Some(nivel) => proyecto::leer(&nivel).map_err(|e| e.to_string()),
    }
}

/// ¿Tiene `buzon` sesión gestionada?
pub fn gestionada(buzon: &str, cfg: &ProyectoConfig) -> bool {
    if buzon.is_empty() {
        return false;
    }
    if es_pm(buzon, cfg) {
        return true;
    }
    let v = cfg.roles_vigentes();
    ["po", "tecnica"]
        .iter()
        .any(|rol| v.get(*rol).and_then(|e| e.buzon.as_deref()) == Some(buzon))
}

/// `(harness, modelo)` del `rol` para el lanzador y el despertar.
pub fn harness_modelo(rol: &str, cfg: &ProyectoConfig) -> (Option<String>, Option<String>) {
    let v = cfg.roles_vigentes();
    (
        roles::harness(&v, rol).map(str::to_string),
        roles::modelo(&v, rol).map(str::to_string),
    )
}
