//! Config del proyecto, registro y roles en Rust (solo lectura, RUST-12).
//!
//! Espejo de `core/config.py`, `core/roles.py`, `core/projects.py` y
//! `core/thresholds.py`: el humano escribe el TOML, aquí solo se lee.
//! Todo tipo que se lee de disco niega campos desconocidos (M-56) en el
//! lector estricto (`proyecto::leer_estricto`, `proyecto::desde_texto`), que
//! usan `relay generar`, el chequeo de config del gate y los tests de
//! config. El lector por defecto (`proyecto::leer`, con su nombre explícito
//! `proyecto::leer_tolerante`) poda las claves desconocidas a cualquier
//! profundidad antes de que los mismos tipos parseen, con un aviso en
//! stderr una vez por proceso: una clave nueva en `main` no tumba al
//! binario instalado anterior (CONFIG-DESFASE-BINARIO).
#![forbid(unsafe_code)]

pub mod alarma;
pub mod cache_arbol;
pub mod local;
pub mod pesado;
pub mod proyecto;
pub mod registro;
pub mod retired;
pub mod roles;
pub mod rutas;
pub mod telegram;
pub mod topes;

pub use proyecto::{
    aviso_sin_gate_entrega, leer, leer_estricto, leer_tolerante, motivo_motor_apagado,
    motor_encendido, project_requires_transitions, DevLimitsCfg, EntregaCfg, FuenteCfg,
    HeavyResources, MapaCfg, MapasCfg, MergeCiCfg, ProyectoConfig, ResourcesCfg, StrOLista,
    UiValor,
};
pub use registro::{leer_registro, registrar_proyecto, EntradaRegistro, Pausado, Registro};
pub use retired::retired_notice;
pub use roles::{
    es_alias_de_rol, es_nombre_po, exigir, harness, modelo, puede, RolEntrada, ACCIONES,
};
pub use rutas::{
    buzon_de_rol_de, buzon_de_rol_en, buzon_de_rol_en_gestion, gestion_de, gestion_de_args,
    gestion_de_entorno, gestion_declarada, gestion_del_checkout_principal, gestion_hasta,
    gestion_raiz, inbox_de, po_con_accion, po_de, po_de_en, po_que_mergea, raiz_inbox, repo_de,
    repo_de_registro, resolver_base, roles_efectivos, roles_efectivos_en, ruta_ticket,
    rutas_de_gestion,
};
pub use topes::{Topes, CLAVES as TOPES_CLAVES};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Errores del lector: siempre con la ruta que falla, nunca en silencio.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// TOML roto o campo desconocido/mal escrito (M-56: falla al leer).
    #[error("{ruta}: TOML roto o campo desconocido ({motivo})")]
    TomlRoto { ruta: String, motivo: String },
    /// Un `.toml` ajeno dentro de `.agent-relay/` (igual que Python).
    #[error("{carpeta}: {nombres} no se lee; fusionalo en proyecto.toml y borralo")]
    Huerfano { carpeta: String, nombres: String },
    /// Entrada de `[roles]` inválida (acción, buzón o modelo).
    #[error("{origen}: {motivo}")]
    Rol {
        origen: String,
        rol: String,
        motivo: String,
    },
    /// A `local.toml` key only the versioned file may decide.
    #[error("{ruta}: local.toml cannot set {claves} (allowed: {})", local::LOCAL_KEYS.join(", "))]
    ClaveLocal { ruta: String, claves: String },
    /// A machine-only table in the versioned file.
    #[error("{ruta}: [{tabla}] belongs in .agent-relay/local.toml")]
    TablaLocal { ruta: String, tabla: String },
    /// Registro ilegible.
    #[error("{ruta}: registro inválido ({motivo})")]
    Registro { ruta: String, motivo: String },
    /// E/S que no es ausencia (la ausencia rige vacío).
    #[error("E/S en {ruta}: {motivo}")]
    Io { ruta: String, motivo: String },
    /// El buzón no tiene la acción.
    #[error("el buzón {buzon:?} no tiene la acción {accion:?} en [roles]")]
    Permiso { buzon: String, accion: String },
    /// La config no serializa a JSON (no pasa con los tipos de hoy).
    #[error("no serializa a JSON ({motivo})")]
    Json { motivo: String },
}

/// Raíz del esquema versionado `schemas/relay-config.v1.json`.
///
/// Junta los tipos que se leen de disco en un solo documento y el test
/// `esquema` falla si el generado difiere del publicado (M-56).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RelayConfigV1 {
    /// La config del proyecto (topes efectivos, roles, reglas, fases).
    pub config: ProyectoConfig,
    /// Una entrada del registro de proyectos.
    pub registro: EntradaRegistro,
}

/// Machine config file holding the `[dist]` section (RUST-FIRMA-ESTABLE)
/// and the single machine tariff table (`[precios]`, TARIFAS-UNA-FUENTE).
const MAQUINA_CONFIG: &str = ".agent-relay/config.toml";

/// Configured `codesign` identity (`[dist] codesign_identity` of the machine
/// config): the stable signature the installed binary keeps across versions.
///
/// `None` means ad-hoc signing: a missing file, a broken one, a missing key
/// or a blank value all fall open to ad-hoc, never red (same fail-open as
/// the machine slot limit in `relay_gate::ranuras`).
#[must_use]
pub fn codesign_identity() -> Option<String> {
    codesign_identity_en(&pesado::home()?)
}

/// [`codesign_identity`] with its home injected (tests).
#[must_use]
pub fn codesign_identity_en(home: &Path) -> Option<String> {
    let texto = std::fs::read_to_string(home.join(MAQUINA_CONFIG)).ok()?;
    let tabla: toml::Table = texto.parse().ok()?;
    tabla
        .get("dist")?
        .get("codesign_identity")?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Machine tariff table (`[precios]` of the machine config): the single
/// source of tariffs every project reads, overridden per entry by its own
/// `.agent-relay/proyecto.toml` (TARIFAS-UNA-FUENTE). A tariff is a number
/// or a table (`entrada`/`cache`/`salida`), the same shapes
/// [`ProyectoConfig::precios`] holds.
///
/// Fail-open like [`codesign_identity`]: a missing file, a broken one or
/// no `[precios]` table reads as no machine tariff, never red. The machine
/// dir `dir` is injected by the caller.
#[must_use]
pub fn precios_maquina_en(dir: &Path) -> std::collections::HashMap<String, serde_json::Value> {
    let Ok(texto) = std::fs::read_to_string(dir.join("config.toml")) else {
        return std::collections::HashMap::new();
    };
    let Ok(tabla) = texto.parse::<toml::Table>() else {
        return std::collections::HashMap::new();
    };
    let Some(precios) = tabla.get("precios").and_then(toml::Value::as_table) else {
        return std::collections::HashMap::new();
    };
    precios
        .iter()
        .filter_map(|(k, v)| serde_json::to_value(v).ok().map(|json| (k.clone(), json)))
        .collect()
}

/// Number under `[topes] <clave>` of the machine config in `dir`; `None`
/// when the file, the table or the key is missing or not a number
/// (fail-open: the caller keeps its default).
#[must_use]
pub fn tope_maquina_en(dir: &Path, clave: &str) -> Option<f64> {
    let texto = std::fs::read_to_string(dir.join("config.toml")).ok()?;
    let tabla: toml::Table = texto.parse().ok()?;
    let v = tabla.get("topes")?.get(clave)?;
    v.as_float().or_else(|| v.as_integer().map(|n| n as f64))
}

/// Temporary directory this machine declares: `[resources] tmp_dir` of the
/// machine config in `dir`. `None` when it is missing, blank or not an
/// existing directory (fail-open: the caller keeps the one it has).
#[must_use]
pub fn tmp_dir_maquina_en(dir: &Path) -> Option<PathBuf> {
    let texto = std::fs::read_to_string(dir.join("config.toml")).ok()?;
    let tabla: toml::Table = texto.parse().ok()?;
    let declarado = tabla.get("resources")?.get("tmp_dir")?.as_str()?.trim();
    let ruta = PathBuf::from(declarado);
    (ruta.is_absolute() && ruta.is_dir()).then_some(ruta)
}

/// Effective tariff table for `proyecto`: the machine table as base, with
/// the project's own `[precios]` winning per entry (TARIFAS-UNA-FUENTE).
/// A project without its own table values entirely off the machine one.
#[must_use]
pub fn precios_efectivos(proyecto: &Path) -> std::collections::HashMap<String, serde_json::Value> {
    let Some(dir) = relay_core::entorno::agent_relay_dir() else {
        return proyecto::leer(proyecto)
            .map(|c| c.precios)
            .unwrap_or_default();
    };
    precios_efectivos_en(proyecto, &dir)
}

/// [`precios_efectivos`] with its machine dir injected (tests).
#[must_use]
pub fn precios_efectivos_en(
    proyecto: &Path,
    dir_maquina: &Path,
) -> std::collections::HashMap<String, serde_json::Value> {
    let mut tabla = precios_maquina_en(dir_maquina);
    if let Ok(config) = proyecto::leer(proyecto) {
        tabla.extend(config.precios);
    }
    tabla
}
