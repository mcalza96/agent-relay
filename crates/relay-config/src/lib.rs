//! Config del proyecto, registro y roles en Rust (solo lectura, RUST-12).
//!
//! Espejo de `core/config.py`, `core/roles.py`, `core/projects.py` y
//! `core/thresholds.py`: el humano escribe el TOML, aquí solo se lee.
//! Todo tipo que se lee de disco niega campos desconocidos (M-56).
#![forbid(unsafe_code)]

pub mod pesado;
pub mod proyecto;
pub mod registro;
pub mod roles;
pub mod topes;

pub use proyecto::{
    leer, HeavyResources, LoteCfg, ProyectoConfig, Regla, ResourcesCfg, StrOLista, UiValor,
};
pub use registro::{leer_registro, EntradaRegistro, Pausado, Registro};
pub use roles::{exigir, harness, modelo, puede, RolEntrada, ACCIONES};
pub use topes::{Topes, CLAVES as TOPES_CLAVES};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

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
