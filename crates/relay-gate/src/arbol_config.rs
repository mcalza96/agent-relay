//! Config fusionada y archivos en disco (REGISTRO-TRAS-MERGE A).
//!
//! La config fusionada (versionado manda, local sigue, legacy rellena) arma
//! la fuente; `escribir_vigente` escribe los tres archivos desde la config en
//! disco. Los tests la usan para montar árboles vigentes.

/// This file, as the workspace names it: part of the generator.
pub(crate) const FUENTE: &str = file!();
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use crate::arbol_fuente::{contenidos, fuente_de, hash_de, Fuente};

/// Nombres de la config en el árbol (misma precedencia que `config.leer`).
/// `RUST-94` los publica: el `generar` nativo lee la misma fuente.
pub const RUTA_CONFIG: &str = ".agent-relay/proyecto.toml";
pub const RUTA_LEGACY: &str = ".scrum.toml";
const TABLA_PROYECTO: &str = "project";

/// Lee un archivo del árbol en disco; `None` si falta o no se lee.
pub(crate) fn leer_archivo(arbol: &Path, nombre: &str) -> Option<String> {
    std::fs::read_to_string(arbol.join(".agent-relay").join(nombre)).ok()
}

/// Hash vigente del árbol en disco, o `None` si falta algún archivo.
#[must_use]
pub fn hash_archivos(arbol: &Path) -> Option<String> {
    let mut textos = BTreeMap::new();
    for nombre in crate::arbol_generado::ARCHIVOS_GENERADOS {
        textos.insert(nombre.to_string(), leer_archivo(arbol, nombre)?);
    }
    Some(hash_de(&textos))
}

/// Fusiona la tabla `[project]` sobre la raíz (la raíz manda), como en Python.
fn aplanar(mut mapa: toml::map::Map<String, toml::Value>) -> toml::map::Map<String, toml::Value> {
    if let Some(toml::Value::Table(tabla)) = mapa.remove(TABLA_PROYECTO) {
        for (k, v) in tabla {
            mapa.entry(k).or_insert(v);
        }
    }
    mapa
}

/// La config fusionada (versionado manda, local sigue, legacy rellena) desde
/// textos ya leídos; el TOML roto se propaga (fail-closed, como en Python).
/// `RUST-94` la publica: el `generar` nativo completa las claves raíz desde
/// la misma fusión que escribe el árbol.
pub fn fusionar_config(
    propio: Option<&str>,
    local: Option<&str>,
    legacy: Option<&str>,
) -> Result<toml::map::Map<String, toml::Value>, String> {
    let mut capas: Vec<toml::map::Map<String, toml::Value>> = Vec::new();
    for texto in [legacy, local, propio].into_iter().flatten() {
        let valor: toml::Value = toml::from_str(texto).map_err(|e| format!("TOML roto: {e}"))?;
        match valor {
            toml::Value::Table(mapa) => capas.push(aplanar(mapa)),
            _ => return Err("la raíz debe ser una tabla".to_string()),
        }
    }
    let mut fusionado = toml::map::Map::new();
    for capa in capas {
        for (k, v) in capa {
            fusionado.insert(k, v);
        }
    }
    Ok(fusionado)
}

fn roles_de(valor: &toml::map::Map<String, toml::Value>) -> BTreeMap<String, Value> {
    match valor.get("roles") {
        Some(toml::Value::Table(roles)) => roles
            .iter()
            .map(|(k, v)| {
                let json: Value = serde_json::to_value(v).unwrap_or(Value::Null);
                (k.clone(), json)
            })
            .collect(),
        _ => BTreeMap::new(),
    }
}

fn skill_min_de(valor: &toml::map::Map<String, toml::Value>) -> Option<String> {
    valor
        .get("skill_min")
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

fn po_y_portavoz(roles: &BTreeMap<String, Value>) -> (String, String) {
    let mapa: HashMap<String, relay_config::RolEntrada> = roles
        .iter()
        .filter_map(|(rol, entrada)| {
            let buzon = entrada
                .get("buzon")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())?;
            Some((
                rol.clone(),
                relay_config::RolEntrada {
                    buzon: Some(buzon.to_string()),
                    ..Default::default()
                },
            ))
        })
        .collect();
    let de = |rol: &str| {
        relay_config::roles::buzon_de_rol(&mapa, rol)
            .unwrap_or_default()
            .to_string()
    };
    (de("po"), de("tecnica"))
}

pub(crate) fn fuente_de_config(valor: &toml::map::Map<String, toml::Value>) -> Fuente {
    let roles = roles_de(valor);
    let (po, portavoz) = po_y_portavoz(&roles);
    fuente_de(&roles, &po, &portavoz, skill_min_de(valor).as_deref())
}

/// Hash que DEBERÍA tener el árbol con la fuente versionada dada.
#[must_use]
pub fn hash_fuente_de(valor: &toml::map::Map<String, toml::Value>) -> String {
    hash_de(&contenidos(&fuente_de_config(valor)))
}

/// Escribe los tres archivos desde la config en disco; devuelve lo cambiado.
///
/// Como `generar` de Python menos la parte de instalación (completar la
/// config y la gestión ajena las decide quien llama): misma fuente, mismo
/// texto, misma idempotencia. Los tests la usan para montar árboles vigentes.
pub fn escribir_vigente(arbol: &Path) -> Result<Vec<String>, String> {
    let propio = std::fs::read_to_string(arbol.join(RUTA_CONFIG)).ok();
    let legacy = std::fs::read_to_string(arbol.join(RUTA_LEGACY)).ok();
    // Same source as the check: local.toml never feeds the generated tree.
    let valor = fusionar_config(propio.as_deref(), None, legacy.as_deref())?;
    let textos = contenidos(&fuente_de_config(&valor));
    let base = arbol.join(".agent-relay");
    std::fs::create_dir_all(&base).map_err(|e| format!("no se crea .agent-relay: {e}"))?;
    let mut cambios = Vec::new();
    let mut nombres: Vec<&String> = textos.keys().collect();
    nombres.sort();
    for nombre in nombres {
        let ruta = base.join(nombre);
        let previo = std::fs::read_to_string(&ruta).ok();
        if previo.as_deref() != Some(textos[nombre].as_str()) {
            std::fs::write(&ruta, &textos[nombre])
                .map_err(|e| format!("no se escribe {nombre}: {e}"))?;
            cambios.push(nombre.clone());
        }
    }
    Ok(cambios)
}
