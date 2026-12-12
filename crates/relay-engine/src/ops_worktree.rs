//! `worktree.clasificar` and `worktree.retiro` ops (RUST-53B), plus the
//! worktree family's config reads (RUST-93B1): mailboxes, effective topes
//! and config validation, all resolved from disk so the nine
//! `scripts/worktree/*.py` files stop importing `core.roles`/`core.thresholds`.
//!
//! Split from [`crate::ops`] by the 400-line cap: the bridge runs the `git`
//! reads, the decision lives here so unit tests answer without processes.
#![forbid(unsafe_code)]

use relay_config::{proyecto, roles, ProyectoConfig};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Seconds per minute: the unit conversion `thresholds.SEG_POR_MIN` existed for.
pub const SEG_POR_MIN: f64 = 60.0;
// Quiet-line floor for the discard offer: single home is
// `relay_config::topes::LINEA_QUIETA_MIN` (same machine constant the
// unregistered-mail flag uses).

/// Config file names the single reader looks for (`NOMBRES` in `core/config.py`).
const NOMBRES: [&str; 3] = [
    ".agent-relay/proyecto.toml",
    ".agent-relay/local.toml",
    ".scrum.toml",
];
/// Legacy thresholds file `thresholds.leer` still merges as a partial.
const ARCHIVO_UMBRALES: &str = "umbrales.json";

/// Directory whose config governs `desde` (mirrors `roles._raiz`: from a
/// file its dirname, then up while no config file names it; the git checkout
/// holding it is still checked, nothing above it is).
pub(crate) fn resolver_base(desde: &Path) -> PathBuf {
    let mut nivel = if desde.is_file() {
        desde
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| desde.to_path_buf())
    } else {
        desde.to_path_buf()
    };
    loop {
        if NOMBRES.iter().any(|nombre| nivel.join(nombre).is_file()) {
            return nivel;
        }
        if nivel.join(".git").exists() {
            return nivel;
        }
        match nivel.parent() {
            Some(padre) => nivel = padre.to_path_buf(),
            None => return nivel,
        }
    }
}

/// First line of a config recipe (what `merge_precheck._motivo` prints).
fn primera_linea(texto: &str) -> String {
    texto.lines().next().unwrap_or("").trim().to_string()
}

/// The live config (roles + topes) governing `base`; `Err` is its recipe.
pub(crate) fn config_vigente(base: &Path) -> Result<ProyectoConfig, String> {
    let dir = resolver_base(base);
    proyecto::leer(&dir).map_err(|e| primera_linea(&e.to_string()))
}

/// `worktree.buzones` as a direct call: the mailboxes ({rol → buzon})
/// under the config governing `base`. Fail-closed: a broken config is
/// `Err(recipe)`, like the Python `ValueError` did.
pub fn buzones(base: &Path) -> Result<BTreeMap<String, String>, String> {
    let config = config_vigente(base)?;
    let mapa = config.roles_vigentes();
    let mut buzones = BTreeMap::new();
    let mut roles_vec: Vec<&str> = mapa.keys().map(String::as_str).collect();
    roles_vec.extend(crate::firmar::ROLES);
    roles_vec.sort();
    roles_vec.dedup();
    for rol in roles_vec {
        if let Some(buzon) = roles::buzon_de_rol(&mapa, rol) {
            buzones.insert(rol.to_string(), buzon.to_string());
        }
    }
    Ok(buzones)
}

/// Management dir of `desde` for the legacy thresholds file (mirrors
/// `thresholds._gestion_de`: an inbox belongs to its parent, a dir holding
/// `umbrales.json` is its own, otherwise the config dir governs).
fn dir_gestion(desde: &Path) -> PathBuf {
    let abs = if desde.is_file() {
        desde
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| desde.to_path_buf())
    } else {
        desde.to_path_buf()
    };
    if abs.file_name().is_some_and(|n| n == "inbox") {
        abs.parent().map(Path::to_path_buf).unwrap_or(abs.clone())
    } else if abs.join(ARCHIVO_UMBRALES).is_file() {
        abs
    } else {
        resolver_base(desde)
    }
}

/// A thresholds source is valid only as a whole (mirrors `_validar`): an
/// unknown key, a non-number or a negative voids the entire file, which the
/// caller then ignores in favour of the standing values.
fn fuente_valida(fuente: &Map<String, Value>) -> bool {
    fuente.iter().all(|(clave, valor)| {
        relay_config::topes::CLAVES.iter().any(|c| *c == clave)
            && !valor.is_boolean()
            && valor.is_number()
            && valor.as_f64().is_some_and(|n| n >= 0.0)
    })
}

/// Effective thresholds over `base` (mirrors `thresholds.leer`): defaults,
/// then the legacy `umbrales.json` partial, then the merged `[topes]` of the
/// TOML files (`legacy < local < propio`, `[project]` flattened first).
/// A broken TOML file errors like the Python did; an unknown key or an
/// invalid value only voids its own table, with a stderr notice.
fn topes_efectivos(base: &Path) -> Result<Map<String, Value>, String> {
    let dir = resolver_base(base);
    let mut efectivos = match serde_json::to_value(relay_config::Topes::default()) {
        Ok(Value::Object(mapa)) => mapa,
        _ => Map::new(),
    };
    let gestion = dir_gestion(base);
    let legado = gestion.join(ARCHIVO_UMBRALES);
    if legado.is_file() {
        match std::fs::read_to_string(&legado) {
            Ok(texto) => match serde_json::from_str::<Value>(&texto) {
                Ok(Value::Object(fuente)) if fuente_valida(&fuente) => {
                    for (clave, valor) in fuente {
                        efectivos.insert(clave, valor);
                    }
                }
                _ => eprintln!(
                    "[bloqueo] {}: umbrales inválidos; rigen los defaults",
                    legado.display()
                ),
            },
            Err(_) => eprintln!(
                "[bloqueo] {}: umbrales ilegibles; rigen los defaults",
                legado.display()
            ),
        }
    }
    let mut tomes: Map<String, Value> = Map::new();
    for nombre in NOMBRES {
        let camino = dir.join(nombre);
        let texto = match std::fs::read_to_string(&camino) {
            Ok(texto) => texto,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(primera_linea(&format!("E/S en {}: {e}", camino.display()))),
        };
        let valor: toml::Value = toml::from_str(&texto)
            .map_err(|e| primera_linea(&format!("{}: TOML roto ({e})", camino.display())))?;
        let mut tabla = match valor {
            toml::Value::Table(t) => t,
            _ => {
                return Err(primera_linea(&format!(
                    "{}: TOML roto (la raíz debe ser una tabla)",
                    camino.display()
                )))
            }
        };
        if let Some(toml::Value::Table(dentro)) = tabla.remove("project") {
            for (clave, valor) in dentro {
                tabla.entry(clave).or_insert(valor);
            }
        }
        if let Some(toml::Value::Table(topes)) = tabla.remove("topes") {
            let json = serde_json::to_value(topes).unwrap_or(Value::Null);
            if let Value::Object(fuente) = json {
                for (clave, valor) in fuente {
                    tomes.insert(clave, valor);
                }
            }
        }
    }
    if tomes.is_empty() {
        // No `[topes]` declared anywhere: nothing more to merge.
    } else if fuente_valida(&tomes) {
        for (clave, valor) in tomes {
            efectivos.insert(clave, valor);
        }
    } else {
        eprintln!("[bloqueo] .agent-relay/proyecto.toml: topes inválidos; rigen los defaults");
    }
    Ok(efectivos)
}

/// Effective thresholds over `base` (with defaults and the legacy file).
#[derive(Debug, Clone, PartialEq)]
pub struct Topes {
    pub ocupada_frescura_s: f64,
    pub reglas_entrega_s: f64,
}

/// `worktree.topes` as a direct call. A broken TOML is `Err(recipe)`.
pub fn topes(base: &Path) -> Result<Topes, String> {
    let efectivos = topes_efectivos(base)?;
    let num = |clave: &str, defecto: f64| {
        efectivos
            .get(clave)
            .and_then(Value::as_f64)
            .unwrap_or(defecto)
    };
    Ok(Topes {
        ocupada_frescura_s: num("ocupada_frescura_s", 900.0),
        reglas_entrega_s: num("reglas_entrega_s", 120.0),
    })
}

/// Busy-freshness threshold over `base` (`0` falls back to 900, like the
/// Python `or`).
#[must_use]
pub fn frescura_ocupada_s(base: &Path) -> f64 {
    topes(base)
        .map(|t| t.ocupada_frescura_s)
        .ok()
        .filter(|x| *x != 0.0)
        .unwrap_or(900.0)
}

/// `worktree.config_valida` as a direct call: `None` when the config
/// governing `base` reads, else the first line of the recipe (what
/// `merge_precheck` refused the merge with).
pub fn config_valida(base: &Path) -> Option<String> {
    config_vigente(base).err()
}
