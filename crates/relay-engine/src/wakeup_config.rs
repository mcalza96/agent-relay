//! Roles y topes para la familia wakeup (RUST-93B3).
//!
//! Espejo mínimo de `scripts/core/roles.py` (`po`, `es_pm`,
//! `es_buzon_gestionado`, `roles_de_buzon`, `harness_modelo`) y de los topes
//! efectivos de `scripts/core/thresholds.py` para los usos de
//! `scripts/wakeup/`. La base se resuelve como `_raiz` de Python: sube hasta
//! el primer nivel con config y para en la raíz git. `None` es "sin base"
//! (igual que `umbrales.leer(None)`): rigen los defaults. Nada de `std::env`:
//! la base entra por valor.

use relay_config::proyecto::{self, ProyectoConfig};
use relay_config::roles;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Buzón histórico sin config (igual que `PO_POR_DEFECTO`).
pub const PO_HISTORICO: &str = "PO";

/// Constantes de máquina de `thresholds.py`: no las puede ajustar ningún
/// proyecto (viven fuera de `POR_DEFECTO`), así que viajan como literales.
pub const ARRANQUE_ESPERA_S: f64 = 60.0;
pub const ARRANQUE_POLL_S: f64 = 2.0;
pub const DESPERTAR_POLL_S: f64 = 20.0;
pub const TOKENS_MUESTREO_CADA_S: f64 = 600.0;
pub const CUOTA_REANUDAR_MIN: f64 = 60.0;
pub const REAP_ALARMA_S: f64 = 30.0;
pub const SEG_POR_MIN: f64 = 60.0;
pub const MIN_POR_HORA: f64 = 60.0;
pub const MS_POR_SEG: f64 = 1000.0;

/// Marcadores de config (igual que `NOMBRES` de `core/config.py`).
const MARCADORES: [&str; 3] = [
    ".agent-relay/proyecto.toml",
    ".agent-relay/local.toml",
    ".scrum.toml",
];

/// Nivel cuya config manda para `desde`, como `_raiz` de Python.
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

/// Roles vigentes (fusión `[por_defecto]` + `[roles]`, como `config()`).
fn vigentes(cfg: &ProyectoConfig) -> HashMap<String, roles::RolEntrada> {
    cfg.roles_vigentes()
}

/// Buzón del rol PO (sin buzon declarado rige el histórico).
pub fn po_de(cfg: &ProyectoConfig) -> String {
    roles::buzon_de_rol(&vigentes(cfg), "po")
        .unwrap_or(PO_HISTORICO)
        .to_string()
}

/// ¿Es un buzón con sesión propia: el PO o una línea `PM-<línea>`?
///
/// Espejo de `roles.es_pm`: un buzón técnico propio NO es PM.
pub fn es_pm(buzon: &str, cfg: &ProyectoConfig) -> bool {
    !buzon.is_empty() && (buzon == po_de(cfg) || buzon.starts_with("PM-"))
}

/// ¿Tiene `buzon` sesión gestionada? Espejo de `es_buzon_gestionado`.
pub fn gestionada(buzon: &str, cfg: &ProyectoConfig) -> bool {
    if buzon.is_empty() {
        return false;
    }
    if es_pm(buzon, cfg) {
        return true;
    }
    let v = vigentes(cfg);
    ["po", "tecnica"]
        .iter()
        .any(|rol| v.get(*rol).and_then(|e| e.buzon.as_deref()) == Some(buzon))
}

/// Roles que ocupa hoy `buzon`, ordenados (espejo de `roles_de_buzon`).
pub fn roles_de_buzon(buzon: &str, cfg: &ProyectoConfig) -> Vec<String> {
    let v = vigentes(cfg);
    let mut roles: Vec<String> = v
        .keys()
        .chain(["po".to_string(), "tecnica".to_string()].iter())
        .filter(|rol| roles::buzon_de_rol(&v, rol.as_str()).is_some_and(|b| b == buzon))
        .cloned()
        .collect();
    roles.sort();
    roles.dedup();
    roles
}

/// `(harness, modelo)` del `rol` para el lanzador y el despertar.
pub fn harness_modelo(rol: &str, cfg: &ProyectoConfig) -> (Option<String>, Option<String>) {
    let v = vigentes(cfg);
    (
        roles::harness(&v, rol).map(str::to_string),
        roles::modelo(&v, rol).map(str::to_string),
    )
}

/// Topes efectivos como JSON (defaults + `[topes]`, como `umbrales.leer`).
pub fn topes_json(cfg: &ProyectoConfig) -> Value {
    serde_json::to_value(&cfg.topes).unwrap_or(Value::Null)
}

/// Ficha del buzón para `wakeup.roles` (falla si la config está rota, como
/// Python: los roles son fail-closed, no caen a defaults en silencio).
pub fn ficha_json(base: Option<&Path>, buzon: &str) -> Result<Value, String> {
    let cfg = leer_para(base)?;
    let (harness, modelo) = match roles_de_buzon(buzon, &cfg).first() {
        Some(rol) => harness_modelo(rol, &cfg),
        None => (None, None),
    };
    Ok(json!({
        "po": po_de(&cfg),
        "es_pm": es_pm(buzon, &cfg),
        "gestionada": gestionada(buzon, &cfg),
        "roles": roles_de_buzon(buzon, &cfg),
        "harness": harness,
        "modelo": modelo,
    }))
}

/// Respuesta de `wakeup.topes`: caen a defaults ante config rota (aviso en
/// `relay config show`), igual que `umbrales.leer`.
pub fn topes_respuesta(base: Option<&Path>) -> Value {
    let cfg = leer_para(base).unwrap_or_else(|_| ProyectoConfig::vacia());
    json!({"topes": topes_json(&cfg)})
}
