//! What a machine may set in `.agent-relay/local.toml` over the versioned
//! `proyecto.toml`: one closed list ([`LOCAL_KEYS`]) and one resolver.
//!
//! `local.toml` is gitignored, so only the main checkout has one: a linked
//! worktree without its own reads the listed keys of its main checkout, and
//! [`con_local`] puts them over the config of a commit. What decides whether
//! a PR enters (gate phases, JUnit, signature, rules, gate caps) is never in
//! the list, so no machine can loosen it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::proyecto::{config_desde_tabla, leer_archivo, ProyectoConfig, Tabla, RUTA_LOCAL};
use crate::Error;

/// This file, as the workspace names it: the generated README lists
/// [`LOCAL_KEYS`], so changing them changes the generator.
pub const FUENTE: &str = file!();

/// Dotted paths `local.toml` may set over `proyecto.toml`; `*` is one level
/// and a listed table admits its entries.
pub const LOCAL_KEYS: [&str; 12] = [
    "roles.*.harness",
    "roles.*.modelo",
    "roles.*.superficie",
    "modelo_claude",
    "entorno_dev.CARGO_BUILD_JOBS",
    "resources.cache.dir",
    "resources.cache.env",
    "resources.seed_build_dirs",
    "estado.piloto",
    "estado.en_sitio",
    "gate_entorno.CARGO_BUILD_JOBS",
    "gate_entorno.NEXTEST_TEST_THREADS",
];

/// Tables where a key outside [`LOCAL_KEYS`] is refused even when the
/// versioned file does not declare it: a role's policy and the gate's env.
const CLOSED: [&str; 2] = ["roles.*", GATE_ENV_TABLE];

/// The table only `local.toml` may carry.
const GATE_ENV_TABLE: &str = "gate_entorno";

/// Whether `pattern` (`*` is one level) names `ruta` or a table above it.
fn covers(pattern: &str, ruta: &[String]) -> bool {
    let levels: Vec<&str> = pattern.split('.').collect();
    levels.len() <= ruta.len() && levels.iter().zip(ruta).all(|(p, r)| *p == "*" || p == r)
}

/// Variables that say what the gate judges and with which programs: never
/// local, not even inside the open `resources.cache.env`.
fn reserved(ruta: &[String]) -> bool {
    covers("resources.cache.env", ruta)
        && ruta
            .get(3)
            .is_some_and(|k| k.starts_with("GATE_") || k == "PATH" || k == "HOME")
}

/// A `local.toml` split by what each key may do.
#[derive(Default)]
struct Split {
    /// Listed keys: they win over the versioned file.
    overrides: Tabla,
    /// Keys the versioned file does not declare: they fill the gap.
    rest: Tabla,
    /// Dotted keys that may not be set here.
    refused: Vec<String>,
}

fn insert_at(table: &mut Tabla, ruta: &[String], value: toml::Value) {
    match ruta {
        [] => {}
        [key] => {
            table.insert(key.clone(), value);
        }
        [key, below @ ..] => {
            let entry = table
                .entry(key.clone())
                .or_insert_with(|| toml::Value::Table(Tabla::new()));
            if let toml::Value::Table(inner) = entry {
                insert_at(inner, below, value);
            }
        }
    }
}

fn split_into(local: Tabla, versioned: Option<&Tabla>, ruta: &mut Vec<String>, out: &mut Split) {
    for (key, value) in local {
        let declared = versioned.and_then(|t| t.get(&key));
        ruta.push(key);
        match value {
            toml::Value::Table(t)
                if !t.is_empty() && declared.is_none_or(toml::Value::is_table) =>
            {
                split_into(t, declared.and_then(toml::Value::as_table), ruta, out);
            }
            // An empty table sets nothing over a declared one.
            toml::Value::Table(t) if t.is_empty() && declared.is_some() => {}
            value => {
                if reserved(ruta) {
                    out.refused.push(ruta.join("."));
                } else if LOCAL_KEYS.iter().any(|p| covers(p, ruta)) {
                    insert_at(&mut out.overrides, ruta, value);
                } else if declared.is_some()
                    || CLOSED
                        .iter()
                        .any(|p| covers(p, ruta) && ruta.len() > p.split('.').count())
                {
                    out.refused.push(ruta.join("."));
                } else {
                    insert_at(&mut out.rest, ruta, value);
                }
            }
        }
        ruta.pop();
    }
}

fn split(local: Tabla, versioned: Option<&Tabla>) -> Split {
    let mut out = Split::default();
    split_into(local, versioned, &mut Vec::new(), &mut out);
    out
}

/// `over` wins per key. A versioned value that should be a table and is not
/// stays as it is: its own error must surface.
fn put_over(base: &mut Tabla, over: Tabla) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) => put_over(b, o),
            (Some(_), toml::Value::Table(_)) => {}
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

/// The `local.toml` that rules in `project`: its own, else the main
/// checkout's for a linked worktree (`true`: inherited).
fn local_of(project: &Path) -> Result<Option<(PathBuf, Tabla, bool)>, Error> {
    let own = project.join(RUTA_LOCAL);
    if let Some(table) = leer_archivo(&own)? {
        return Ok(Some((own, table, false)));
    }
    let Some(main) = crate::rutas::principal_con_local(project) else {
        return Ok(None);
    };
    let path = main.join(RUTA_LOCAL);
    Ok(leer_archivo(&path)?.map(|table| (path, table, true)))
}

/// One stderr line per process and distinct text: two projects of one
/// process each get theirs.
fn warn_once(text: String) {
    static SEEN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if !seen.contains(&text) {
        eprintln!("[aviso] {text}");
        seen.insert(text);
    }
}

fn refuse(origin: &Path, keys: &[String], tolerant: bool) -> Result<(), Error> {
    if keys.is_empty() {
        return Ok(());
    }
    let error = Error::ClaveLocal {
        ruta: origin.display().to_string(),
        claves: keys.join(", "),
    };
    if !tolerant {
        return Err(error);
    }
    warn_once(format!("{error}; ignored"));
    Ok(())
}

/// The versioned table with this machine's `local.toml` merged: the listed
/// keys win, the project's own file also fills what `versioned` does not
/// declare (`gestion`, mailboxes), and anything else is refused (strict) or
/// ignored with a warning (tolerant). A worktree inherits the listed keys
/// only, and never fails on what its main checkout should fix.
pub(crate) fn merge(project: &Path, versioned: Tabla, tolerant: bool) -> Result<Tabla, Error> {
    let Some((origin, local, inherited)) = local_of(project)? else {
        return Ok(versioned);
    };
    let split = split(local, Some(&versioned));
    refuse(&origin, &split.refused, tolerant || inherited)?;
    let mut merged = if inherited {
        versioned
    } else {
        crate::proyecto::fusionar(split.rest, versioned)
    };
    put_over(&mut merged, split.overrides);
    Ok(merged)
}

/// `config` (read from a commit) with the listed keys of `project`'s
/// `local.toml` over it. For the environment of a run only: the phases and
/// caps of a gate come from `config` itself.
pub fn con_local(config: &ProyectoConfig, project: &Path) -> Result<ProyectoConfig, Error> {
    let overrides = local_of(project)?.map(|(_, local, _)| split(local, None).overrides);
    let Some(overrides) = overrides.filter(|o| !o.is_empty()) else {
        return Ok(config.clone());
    };
    let origin = project.join(RUTA_LOCAL).display().to_string();
    let mut table = Tabla::try_from(config).map_err(|e| Error::TomlRoto {
        ruta: origin.clone(),
        motivo: e.to_string(),
    })?;
    put_over(&mut table, overrides);
    config_desde_tabla(table, config.ruta.clone(), &origin, true)
}

/// Takes the local-only table out of a versioned one: refused in strict
/// mode, dropped with a warning in tolerant mode.
pub(crate) fn only_versioned(
    table: &mut Tabla,
    origin: &Path,
    tolerant: bool,
) -> Result<(), Error> {
    if table.remove(GATE_ENV_TABLE).is_none() {
        return Ok(());
    }
    let error = Error::TablaLocal {
        ruta: origin.display().to_string(),
        tabla: GATE_ENV_TABLE.to_string(),
    };
    if !tolerant {
        return Err(error);
    }
    warn_once(format!("{error}; ignored"));
    Ok(())
}
