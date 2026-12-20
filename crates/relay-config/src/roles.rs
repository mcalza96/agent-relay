//! Roles, harness, modelo y permisos (`[roles]`): ¿este buzón puede X?
//!
//! Espejo de `scripts/core/roles.py`: `harness(rol)`, `modelo(rol)` y
//! `puede(buzon, accion)`. Sin archivo rige lo histórico (todo permitido);
//! con config, una acción no listada se rechaza. Nada de `std::env`: las
//! tablas ya parseadas entran por valor.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::proyecto::ProyectoConfig;
use crate::Error;

/// Lista cerrada del ticket: una acción fuera de aquí es error de config.
pub const ACCIONES: &[&str] = &[
    "aprobar:tecnica",
    "aprobar:po",
    "mergear",
    "cerrar",
    "asignar",
    "sin-rojo",
    "candados-ok",
    "autoriza:sin-rojo",
    "autoriza:candados-ok",
    "autoriza:tope",
];

/// Buzón histórico del PO cuando nadie lo declara (nunca literales sueltos).
///
/// PO-BUZON-UNICO: privado a este crate. El único lector es el resolver
/// (`buzon_de_rol`); cada crate pregunta por rol y nunca nombra el histórico.
const PO_POR_DEFECTO: &str = "PO";

/// ¿Es `nombre` el nombre canónico del rol dueño (`PO`)? El alias
/// `relay inbox send --to PO` lo resuelve al buzón declarado, aunque el rol
/// lea hoy otro buzón.
#[must_use]
pub fn es_nombre_po(nombre: &str) -> bool {
    nombre == PO_POR_DEFECTO
}

/// ¿Es `nombre` un alias de rol del dueño (`PO-costos`): el canónico `PO` o
/// el buzón que el rol lee hoy? Un alias sin buzón real nunca abre un buzón
/// fantasma.
#[must_use]
pub fn es_alias_de_rol(nombre: &str, po: &str) -> bool {
    [PO_POR_DEFECTO, po]
        .iter()
        .any(|rol| nombre.starts_with(&format!("{rol}-")))
}

/// ¿Pertenece a la familia cerrada (`AUTORIZACION-TIPADA`, fail-closed)?
#[must_use]
pub fn es_autorizacion(accion: &str) -> bool {
    accion == "sin-rojo" || accion == "candados-ok" || accion.starts_with("autoriza:")
}

/// Una entrada de `[roles.<rol>]`: todo opcional, como en Python.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RolEntrada {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buzon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modelo: Option<String>,
    /// Where the role's processes run visibly (a surface adapter name under
    /// `adapters/`); absent means launched directly, as always.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superficie: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub acciones: Vec<String>,
}

impl RolEntrada {
    /// Valida la entrada (`_validar` de `roles.py`): acciones cerradas,
    /// buzón con forma de buzón y modelo no vacío. El `harness` queda sin
    /// validar aquí: sus valores viven en los adapters y los fija RUST-31.
    pub fn validar(&self, rol: &str, origen: &str) -> Result<(), Error> {
        if let Some(buzon) = &self.buzon {
            let bien = !buzon.is_empty()
                && buzon.starts_with(|c: char| c.is_alphanumeric())
                && buzon
                    .chars()
                    .all(|c| c.is_alphanumeric() || "._-".contains(c));
            if !bien {
                return Err(Error::Rol {
                    origen: origen.to_string(),
                    rol: rol.to_string(),
                    motivo: format!("[roles.{rol}].buzon inválido ({buzon:?})"),
                });
            }
        }
        for accion in &self.acciones {
            if !ACCIONES.contains(&accion.as_str()) {
                return Err(Error::Rol {
                    origen: origen.to_string(),
                    rol: rol.to_string(),
                    motivo: format!("[roles.{rol}] acción desconocida {accion:?}"),
                });
            }
        }
        if let Some(modelo) = &self.modelo {
            if modelo.trim().is_empty() {
                return Err(Error::Rol {
                    origen: origen.to_string(),
                    rol: rol.to_string(),
                    motivo: format!("[roles.{rol}].modelo debe ser una cadena no vacía"),
                });
            }
        }
        Ok(())
    }
}

/// `[por_defecto]` completa lo que `[roles]` no declara; lo declarado gana.
#[must_use]
pub fn vigentes(
    por_defecto: &HashMap<String, RolEntrada>,
    declarados: &HashMap<String, RolEntrada>,
) -> HashMap<String, RolEntrada> {
    let mut roles = HashMap::new();
    for rol in por_defecto.keys().chain(declarados.keys()) {
        let base = por_defecto.get(rol);
        let declarado = declarados.get(rol);
        let entrada = match (base, declarado) {
            (Some(b), Some(d)) => RolEntrada {
                buzon: d.buzon.clone().or_else(|| b.buzon.clone()),
                harness: d.harness.clone().or_else(|| b.harness.clone()),
                modelo: d.modelo.clone().or_else(|| b.modelo.clone()),
                superficie: d.superficie.clone().or_else(|| b.superficie.clone()),
                acciones: if d.acciones.is_empty() {
                    b.acciones.clone()
                } else {
                    d.acciones.clone()
                },
            },
            (Some(b), None) => b.clone(),
            (None, Some(d)) => d.clone(),
            (None, None) => continue,
        };
        roles.insert(rol.clone(), entrada);
    }
    roles
}

/// Buzón declarado para `rol`: `po` y `tecnica` responden siempre.
///
/// `po` sin declaración lee [`PO_POR_DEFECTO`]; `tecnica` sin declaración lee
/// el buzón del PO (decisión del dueño 2026-12-18): para volver a `claude`
/// la gestión declara `buzon = "claude"` en `[roles.tecnica]`.
#[must_use]
pub fn buzon_de_rol<'a>(roles: &'a HashMap<String, RolEntrada>, rol: &str) -> Option<&'a str> {
    match rol {
        "po" => Some(
            roles
                .get("po")
                .and_then(|e| e.buzon.as_deref())
                .unwrap_or(PO_POR_DEFECTO),
        ),
        "tecnica" => roles
            .get("tecnica")
            .and_then(|e| e.buzon.as_deref())
            .or_else(|| buzon_de_rol(roles, "po")),
        otro => roles.get(otro).and_then(|e| e.buzon.as_deref()),
    }
}

/// ¿Es `buzon` el buzón de algún rol vigente (`[roles]` + `[por_defecto]`)?
///
/// El nombre no decide el rol: un buzón llamado `PM-x` sin rol declarado no
/// es gestionado. `po` y `tecnica` responden siempre (su buzón por defecto).
#[must_use]
pub fn es_buzon_de_rol(roles: &HashMap<String, RolEntrada>, buzon: &str) -> bool {
    !buzon.is_empty()
        && roles
            .keys()
            .chain(["po".to_string(), "tecnica".to_string()].iter())
            .any(|rol| buzon_de_rol(roles, rol) == Some(buzon))
}

/// ¿Es un buzón con sesión propia: el PO o el buzón de un rol declarado?
///
/// El nombre no decide el rol: un buzón sin rol declarado no es gestionado.
#[must_use]
pub fn es_pm(buzon: &str, cfg: &ProyectoConfig) -> bool {
    es_buzon_de_rol(&crate::rutas::roles_efectivos(cfg), buzon)
}

/// Roles que ocupa hoy `buzon`, ordenados.
#[must_use]
pub fn roles_de_buzon(buzon: &str, cfg: &ProyectoConfig) -> Vec<String> {
    let v = crate::rutas::roles_efectivos(cfg);
    let mut roles: Vec<String> = v
        .keys()
        .chain(["po".to_string(), "tecnica".to_string()].iter())
        .filter(|rol| buzon_de_rol(&v, rol.as_str()).is_some_and(|b| b == buzon))
        .cloned()
        .collect();
    roles.sort();
    roles.dedup();
    roles
}

/// Buzón del único rol que declara `accion`; `None` si ninguno o varios la
/// declaran (ambiguo: el llamador decide su respaldo).
#[must_use]
pub fn buzon_con_accion<'a>(
    roles: &'a HashMap<String, RolEntrada>,
    accion: &str,
) -> Option<&'a str> {
    let mut con: Vec<&String> = roles
        .iter()
        .filter(|(_, e)| e.acciones.iter().any(|a| a == accion))
        .map(|(rol, _)| rol)
        .collect();
    if con.len() != 1 {
        return None;
    }
    con.pop().and_then(|rol| buzon_de_rol(roles, rol))
}

/// Harness del `rol`, o `None` si no se declara.
#[must_use]
pub fn harness<'a>(roles: &'a HashMap<String, RolEntrada>, rol: &str) -> Option<&'a str> {
    roles.get(rol).and_then(|e| e.harness.as_deref())
}

/// Surface of the `rol`, or `None` when it declares none.
#[must_use]
pub fn superficie<'a>(roles: &'a HashMap<String, RolEntrada>, rol: &str) -> Option<&'a str> {
    roles
        .get(rol)
        .and_then(|e| e.superficie.as_deref())
        .filter(|s| !s.is_empty())
}

/// Modelo del `rol`, o `None` si no se declara.
#[must_use]
pub fn modelo<'a>(roles: &'a HashMap<String, RolEntrada>, rol: &str) -> Option<&'a str> {
    roles.get(rol).and_then(|e| e.modelo.as_deref())
}

/// ¿Tiene este buzón `accion`? Espejo de `roles.puede` (sin el `base`).
///
/// Sin roles (sin archivo) vale lo histórico: todo permitido.
/// `AUTORIZACION-TIPADA` es fail-closed: sin `acciones` declaradas en
/// ningún rol, nada autorizable se permite.
#[must_use]
pub fn puede(roles: &HashMap<String, RolEntrada>, buzon: &str, accion: &str) -> bool {
    if !ACCIONES.contains(&accion) {
        return false;
    }
    let declaradas: Vec<&str> = roles
        .values()
        .flat_map(|e| e.acciones.iter().map(String::as_str))
        .collect();
    if es_autorizacion(accion) {
        if declaradas.is_empty() {
            return false;
        }
        return roles
            .iter()
            .filter(|(_, e)| e.acciones.iter().any(|a| a == accion))
            .any(|(rol, _)| buzon_de_rol(roles, rol) == Some(buzon));
    }
    if roles.is_empty() || declaradas.is_empty() {
        return true;
    }
    roles
        .iter()
        .filter(|(_, e)| e.acciones.iter().any(|a| a == accion))
        .any(|(rol, _)| buzon_de_rol(roles, rol) == Some(buzon))
}

/// Rechaza con el motivo claro si el buzón no tiene la acción.
pub fn exigir(roles: &HashMap<String, RolEntrada>, buzon: &str, accion: &str) -> Result<(), Error> {
    if puede(roles, buzon, accion) {
        Ok(())
    } else {
        Err(Error::Permiso {
            buzon: buzon.to_string(),
            accion: accion.to_string(),
        })
    }
}
