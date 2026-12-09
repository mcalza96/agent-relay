//! `worktree.clasificar` and `worktree.retiro` ops (RUST-53B), plus the
//! worktree family's config reads (RUST-93B1): mailboxes, effective topes
//! and config validation, all resolved from disk so the nine
//! `scripts/worktree/*.py` files stop importing `core.roles`/`core.thresholds`.
//!
//! Split from [`crate::ops`] by the 400-line cap: the bridge runs the `git`
//! reads, the decision lives here so unit tests answer without processes.
#![forbid(unsafe_code)]

use relay_config::topes::LINEA_QUIETA_MIN;
use relay_config::{proyecto, roles, ProyectoConfig};
use serde_json::{json, Map, Value};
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

/// Mailboxes of the signing roles under the config governing `base`
/// (mirrors `approvals._buzon_de_rol` over `roles.po`/`roles.tecnica`).
pub(crate) fn buzones_vigentes(config: &ProyectoConfig) -> BTreeMap<String, String> {
    let mapa = config.roles_vigentes();
    let mut buzones = BTreeMap::new();
    for rol in crate::firmar::ROLES {
        let buzon = match roles::buzon_de_rol(&mapa, rol) {
            Some(b) => b.to_string(),
            None => {
                if rol == "po" {
                    roles::PO_POR_DEFECTO.to_string()
                } else {
                    roles::BUZON_TECNICO_HISTORICO.to_string()
                }
            }
        };
        buzones.insert(rol.to_string(), buzon);
    }
    buzones
}

/// Roles each mailbox holds today, over the signing roles only (mirrors
/// `approvals._roles_de_buzon`: po and tecnica coinciding cover each other).
pub(crate) fn roles_por_buzon(buzones: &BTreeMap<String, String>) -> BTreeMap<String, Vec<String>> {
    let mut mapa: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (rol, buzon) in buzones {
        mapa.entry(buzon.clone()).or_default().push(rol.clone());
    }
    for roles in mapa.values_mut() {
        roles.sort();
    }
    mapa
}

/// `worktree.buzones`: `{"buzones": {rol: buzon}}` under `base`, or
/// `{"buzon": ...|null}` for a single `rol`. Fail-closed: a broken config
/// answers `{"error": recipe}`, like the Python `ValueError` did.
pub fn buzones_op(carga: &Value) -> Value {
    let base = carga.get("base").and_then(Value::as_str).unwrap_or("");
    let config = match config_vigente(Path::new(base)) {
        Ok(config) => config,
        Err(motivo) => return json!({"error": motivo}),
    };
    let mapa = config.roles_vigentes();
    if let Some(rol) = carga.get("rol").and_then(Value::as_str) {
        return match roles::buzon_de_rol(&mapa, rol) {
            Some(buzon) => json!({"buzon": buzon}),
            None => json!({"buzon": Value::Null}),
        };
    }
    let mut buzones = BTreeMap::new();
    let mut roles: Vec<&str> = mapa.keys().map(String::as_str).collect();
    roles.extend(crate::firmar::ROLES);
    roles.sort();
    roles.dedup();
    for rol in roles {
        if let Some(buzon) = roles::buzon_de_rol(&mapa, rol) {
            buzones.insert(rol.to_string(), buzon.to_string());
        }
    }
    json!({"buzones": buzones})
}

/// `worktree.clasificar`: the class of a worktree from gathered evidence.
///
/// `adelanto` is only read when `ancestro` is false.
pub(crate) fn worktree_clasificar_op(payload: &Value) -> Value {
    let clase = if payload
        .get("ocupado")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        "en_uso"
    } else if !payload
        .get("existe")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        "ausente"
    } else if !payload
        .get("porcelain")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .is_empty()
    {
        "sucia"
    } else if !payload
        .get("ancestro")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        "adelantada"
    } else {
        "removible"
    };
    json!({
        "clase": clase,
        "adelanto": payload.get("adelanto").and_then(Value::as_u64).unwrap_or(0),
    })
}

/// `worktree.retiro`: keep or retire a terminal worktree.
///
/// Pure over receipt state, class and age; the bridge executes (conserve,
/// unlock, remove) and prints the line.
pub(crate) fn worktree_retiro_op(payload: &Value) -> Value {
    use relay_git::worktree::{Class, Verdict};
    let clase = match payload.get("clase").and_then(Value::as_str).unwrap_or("") {
        "sucia" => Class::Dirty,
        "adelantada" => Class::Ahead(payload.get("adelanto").and_then(Value::as_u64).unwrap_or(0)),
        "en_uso" => Class::InUse,
        "ausente" => Class::Missing,
        _ => Class::Removable,
    };
    let veredicto = Verdict::decide(
        payload.get("estado").and_then(Value::as_str).unwrap_or(""),
        payload
            .get("terminal")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        payload
            .get("integrada")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        &clase,
        payload.get("horas").and_then(Value::as_f64).unwrap_or(0.0),
        payload
            .get("tope_horas")
            .and_then(Value::as_f64)
            .unwrap_or(24.0),
    );
    match veredicto {
        Verdict::Keep(motivo) => json!({"decision": "quedarse", "motivo": motivo}),
        Verdict::Retire { conserve } => json!({"decision": "retirar", "conservar": conserve}),
    }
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

/// `worktree.topes`: effective thresholds over `base` plus the machine
/// constants the worktree family read from `core.thresholds`.
/// `{"topes": {...}, "constantes": {seg_por_min, linea_quieta_min,
/// libro_gate_avisos_k}}`; a broken TOML answers `{"error": recipe}`.
pub fn topes_op(carga: &Value) -> Value {
    let base = carga.get("base").and_then(Value::as_str).unwrap_or("");
    match topes_efectivos(Path::new(base)) {
        Ok(efectivos) => {
            let topes = |clave: &str| efectivos.get(clave).cloned().unwrap_or(Value::Null);
            json!({
                "topes": {
                    "ocupada_frescura_s": topes("ocupada_frescura_s"),
                    "reglas_entrega_s": topes("reglas_entrega_s"),
                },
                "constantes": {
                    "seg_por_min": SEG_POR_MIN,
                    "linea_quieta_min": LINEA_QUIETA_MIN,
                    "libro_gate_avisos_k": relay_gate::delivery::BOOK_WARNINGS,
                },
            })
        }
        Err(motivo) => json!({"error": motivo}),
    }
}

/// `worktree.config_valida`: `{"motivo": null}` when the config governing
/// `base` reads, else the first line of the recipe (what
/// `merge_precheck` refused the merge with).
pub fn config_valida_op(carga: &Value) -> Value {
    let base = carga.get("base").and_then(Value::as_str).unwrap_or("");
    match config_vigente(Path::new(base)) {
        Ok(_) => json!({"motivo": Value::Null}),
        Err(motivo) => json!({"motivo": motivo}),
    }
}

#[cfg(test)]
mod pruebas {
    use super::{worktree_clasificar_op, worktree_retiro_op};
    use serde_json::{json, Value};

    fn clase(carga: serde_json::Value) -> String {
        worktree_clasificar_op(&carga)
            .get("clase")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }

    #[test]
    fn clasificar_lee_la_misma_tabla_que_el_barrido() {
        assert_eq!(clase(json!({"ocupado": true, "existe": true})), "en_uso");
        assert_eq!(clase(json!({"ocupado": false, "existe": false})), "ausente");
        assert_eq!(clase(json!({"existe": true, "porcelain": " M x"})), "sucia");
        assert_eq!(
            clase(json!({"existe": true, "porcelain": "", "ancestro": false, "adelanto": 3})),
            "adelantada"
        );
        assert_eq!(
            clase(json!({"existe": true, "porcelain": "", "ancestro": true})),
            "removible"
        );
    }

    fn retiro(clase: &str, horas: f64) -> (String, bool) {
        let r = worktree_retiro_op(&json!({
            "estado": "superseded", "terminal": true, "integrada": false,
            "clase": clase, "horas": horas, "tope_horas": 24.0,
        }));
        (
            r.get("decision")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            r.get("conservar").and_then(Value::as_bool).unwrap_or(false),
        )
    }

    #[test]
    fn retiro_conserva_sucio_y_respeta_joven() {
        assert_eq!(retiro("removible", 48.0), ("retirar".to_string(), false));
        assert_eq!(retiro("sucia", 48.0), ("retirar".to_string(), true));
        assert_eq!(retiro("removible", 1.0).0, "quedarse".to_string());
        assert_eq!(retiro("en_uso", 99.0).0, "quedarse".to_string());
    }
}
