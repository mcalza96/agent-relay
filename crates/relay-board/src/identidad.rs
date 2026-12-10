//! Identidad de roles y topes para board y gate (RUST-93B4).
//!
//! Espejo de lectura de `core/roles.py` (`po`, `buzones_del_rol`) y
//! `core/thresholds.py` (`po_espera_min`, `pendientes_tope_s`): los usos que
//! `scripts/board/` y `scripts/gate/` hacían de esos módulos. La config ya
//! parseada entra por valor; nada de `std::env` ni reloj.

use relay_config::ProyectoConfig;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Valores que board y gate leían de `core.roles` / `core.thresholds`.
#[derive(Debug, Clone, PartialEq)]
pub struct Valores {
    /// Buzón del rol PO (`roles.po`).
    pub po: String,
    /// Buzones firmantes (`roles.buzones_del_rol`: PO y técnica, sin duplicados).
    pub buzones: Vec<String>,
    /// Minutos de quietud antes de avisar al PO (`topes.po_espera_min`).
    pub po_espera_min: f64,
    /// Tope del bloque de pendientes (`thresholds.pendientes_tope_s`): aún sin fijar.
    pub pendientes_tope_s: Option<f64>,
}

/// Buzón del rol PO sobre la config vigente (`roles.po`).
#[must_use]
pub fn po_de(config: &ProyectoConfig) -> String {
    let roles = config.roles_vigentes();
    relay_config::roles::buzon_de_rol(&roles, "po")
        .unwrap_or(relay_config::roles::PO_POR_DEFECTO)
        .to_string()
}

/// Buzón del rol técnica sobre la config vigente (`roles.tecnica`).
#[must_use]
pub fn tecnica_de(config: &ProyectoConfig) -> String {
    let roles = config.roles_vigentes();
    relay_config::roles::buzon_de_rol(&roles, "tecnica")
        .unwrap_or(relay_config::roles::BUZON_TECNICO_HISTORICO)
        .to_string()
}

/// Buzones firmantes sin duplicados (`roles.buzones_del_rol`).
#[must_use]
pub fn buzones_de(config: &ProyectoConfig) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    [po_de(config), tecnica_de(config)]
        .into_iter()
        .filter(|b| seen.insert(b.clone()))
        .collect()
}

/// Umbral de espera del PO (`umbrales.leer(root)["po_espera_min"]`).
#[must_use]
pub fn po_espera_min_de(config: &ProyectoConfig) -> f64 {
    config.topes.po_espera_min
}

/// Tope del bloque de pendientes: `None`, igual que
/// `thresholds.pendientes_tope_s` (el dueño aún no fija el valor; sin tope no
/// hay deadline activo).
#[must_use]
pub fn pendientes_tope_s() -> Option<f64> {
    None
}

/// Los cuatro valores sobre la config vigente.
#[must_use]
pub fn valores_de(config: &ProyectoConfig) -> Valores {
    Valores {
        po: po_de(config),
        buzones: buzones_de(config),
        po_espera_min: po_espera_min_de(config),
        pendientes_tope_s: pendientes_tope_s(),
    }
}

/// Nombres de config que deciden la raíz (`contrato.NOMBRES` en Python).
const NOMBRES: [&str; 3] = [
    ".agent-relay/proyecto.toml",
    ".agent-relay/local.toml",
    ".scrum.toml",
];

/// ¿Tiene `nivel` algún archivo de config (`contrato.ruta`)?
fn tiene_config(nivel: &Path) -> bool {
    NOMBRES.iter().any(|n| nivel.join(n).is_file())
}

/// Sube desde `partida` (archivo o carpeta) hasta la carpeta con config, sin
/// pasar del techo git (`roles._raiz` en Python).
fn raiz_config(partida: &Path) -> PathBuf {
    let mut nivel = if partida.is_file() {
        partida.parent().unwrap_or(partida).to_path_buf()
    } else {
        partida.to_path_buf()
    };
    let mut tope = nivel.clone();
    while !tope.join(".git").exists() {
        match tope.parent() {
            Some(padre) => tope = padre.to_path_buf(),
            None => break,
        }
    }
    while !tiene_config(&nivel) && nivel != tope {
        match nivel.parent() {
            Some(padre) => nivel = padre.to_path_buf(),
            None => break,
        }
    }
    nivel
}

/// Valores que `scripts/cli/relay.py`, el puerto y el archivo de sesiones
/// leían de `core.roles`.
///
/// `po` y `tecnica` con sus históricos sin config; `roles_de` resuelve cada
/// buzón pedido (`roles.roles_de_buzon`); `es_pm` dice si cada buzón pedido
/// está gestionado (`roles.es_pm`); `harness` y `modelo` declaran cada rol
/// pedido (`roles.harness`, `roles.modelo`), `None` si no se declara.
#[derive(Debug, Clone, PartialEq)]
pub struct ValoresRoles {
    /// Buzón del rol PO (`roles.po`).
    pub po: String,
    /// Buzón del rol técnica (`roles.tecnica`).
    pub tecnica: String,
    /// Roles que ocupa cada buzón pedido, ordenados.
    pub roles_de: BTreeMap<String, Vec<String>>,
    /// Si cada buzón pedido está gestionado (`roles.es_pm`).
    pub es_pm: BTreeMap<String, bool>,
    /// Harness declarado de cada rol pedido.
    pub harness: BTreeMap<String, Option<String>>,
    /// Modelo declarado de cada rol pedido.
    pub modelo: BTreeMap<String, Option<String>>,
}

/// Los valores de roles sobre la config vigente para `partida`.
///
/// `partida` puede ser repo, gestión, buzón o archivo: se sube como
/// `roles._raiz` antes de leer. Sin config rigen los históricos, igual que
/// en Python; con config rota falla, igual que `roles.po`.
pub fn valores_roles_en(
    partida: &Path,
    buzones: &[String],
    roles: &[String],
) -> Result<ValoresRoles, relay_config::Error> {
    let config = relay_config::leer(&raiz_config(partida))?;
    let vigentes = config.roles_vigentes();
    Ok(ValoresRoles {
        po: po_de(&config),
        tecnica: tecnica_de(&config),
        roles_de: buzones
            .iter()
            .map(|b| {
                (
                    b.clone(),
                    relay_engine::wakeup_config::roles_de_buzon(b, &config),
                )
            })
            .collect(),
        es_pm: buzones
            .iter()
            .map(|b| (b.clone(), relay_engine::wakeup_config::es_pm(b, &config)))
            .collect(),
        harness: roles
            .iter()
            .map(|r| {
                (
                    r.clone(),
                    relay_config::roles::harness(&vigentes, r).map(str::to_string),
                )
            })
            .collect(),
        modelo: roles
            .iter()
            .map(|r| {
                (
                    r.clone(),
                    relay_config::roles::modelo(&vigentes, r).map(str::to_string),
                )
            })
            .collect(),
    })
}

/// Lee la config vigente para `partida` y devuelve los valores de board+gate.
///
/// `partida` puede ser repo, gestión, buzón o archivo: se sube como
/// `roles._raiz` antes de leer. Sin config rigen los históricos, igual que en
/// Python.
pub fn valores_en(partida: &Path) -> Result<Valores, relay_config::Error> {
    relay_config::leer(&raiz_config(partida)).map(|config| valores_de(&config))
}
