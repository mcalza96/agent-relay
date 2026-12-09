//! The project's build cache carried into a tree's own toolchain config.
//!
//! `[resources.cache]` resolves to an env (`proyecto::cache_env`), but only
//! the processes the core spawns get that env: a dev's commands run inside
//! the harness service, a PM's inside its own shell. So the cache lives in
//! the tree itself, in the config file its toolchain reads whoever runs it.
//! Only missing keys are added; what the tree's owner set is never changed.
//!
//! Toolchains: Cargo (`Cargo.toml` → `.cargo/config.toml`). Another one adds
//! its own translation here, next to this one.

use std::collections::BTreeMap;
use std::path::Path;

/// What [`asegurar`] found in one tree.
#[derive(Debug, PartialEq, Eq)]
pub enum Estado {
    /// No toolchain this module knows, or the project declares no cache.
    NoAplica,
    /// Every cache key was already there.
    Activa,
    /// These keys were missing (and written, unless it was a dry run).
    Faltaban(Vec<String>),
}

/// Ensures `dir`'s toolchain config carries `cache` (the resolved
/// `[resources.cache]` env); with `escribir` false only reports.
///
/// Errors only when the existing config cannot be read or parsed: then it is
/// left untouched.
pub fn asegurar(
    cache: &BTreeMap<String, String>,
    dir: &Path,
    escribir: bool,
) -> Result<Estado, String> {
    if !dir.join("Cargo.toml").is_file() {
        return Ok(Estado::NoAplica);
    }
    let claves: Vec<(&String, &String)> = cache.iter().filter(|(k, _)| *k != "PATH").collect();
    if claves.is_empty() {
        return Ok(Estado::NoAplica);
    }
    let ruta = dir.join(".cargo/config.toml");
    let mut tabla: toml::Table = match std::fs::read_to_string(&ruta) {
        Ok(texto) => toml::from_str(&texto).map_err(|e| format!("{}: {e}", ruta.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => toml::Table::new(),
        Err(e) => return Err(format!("{}: {e}", ruta.display())),
    };
    let mut faltan = Vec::new();
    for (k, v) in claves {
        let (seccion, clave) = if k == "RUSTC_WRAPPER" {
            ("build", "rustc-wrapper")
        } else {
            ("env", k.as_str())
        };
        let tabla_seccion = tabla
            .entry(seccion)
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        let Some(t) = tabla_seccion.as_table_mut() else {
            return Err(format!("{}: [{seccion}] is not a table", ruta.display()));
        };
        if !t.contains_key(clave) {
            t.insert(clave.to_string(), toml::Value::String(v.clone()));
            faltan.push(format!("{seccion}.{clave}"));
        }
    }
    if faltan.is_empty() {
        return Ok(Estado::Activa);
    }
    if escribir {
        let texto = toml::to_string(&tabla).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(dir.join(".cargo")).map_err(|e| e.to_string())?;
        std::fs::write(&ruta, texto).map_err(|e| format!("{}: {e}", ruta.display()))?;
    }
    Ok(Estado::Faltaban(faltan))
}

/// [`asegurar`] with the cache of the project at `project` (fail-open: a
/// project that does not read, or declares no cache, changes nothing).
pub fn asegurar_proyecto(project: &Path, dir: &Path, escribir: bool) -> Result<Estado, String> {
    let Ok(config) = crate::proyecto::leer(project) else {
        return Ok(Estado::NoAplica);
    };
    let (cache, _) = crate::proyecto::cache_env(&config);
    asegurar(&cache, dir, escribir)
}
