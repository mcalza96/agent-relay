//! RESOURCES-SLOTS: the PATH that routes heavy commands through a slot.
//!
//! For each program named in `[resources.heavy]` the core writes a shim in
//! `~/.agent-relay/shims/<digest>/` that runs `relay recursos slot`, and
//! returns `PATH` with that directory first. Every process that already gets
//! the project env (dev launch, gate) then takes a machine slot for heavy
//! calls; the limit and the locks live in `relay_gate::ranuras`. Fails
//! open: a program not on PATH or an unwritable shim leaves it unwrapped
//! with one warning.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use crate::proyecto::ProyectoConfig;

/// Root of the shim directories, under the machine dir
/// (`AGENT_RELAY_DIR`, else `~/.agent-relay`): the test setup's scratch
/// machine dir isolates them like the slots, so a test never writes shims
/// pointing at its own test binary into the real one.
pub const SHIMS: &str = "shims";

/// `(PATH env, warnings)` for the project's heavy commands; empty without
/// `[resources.heavy]`. Uses the running binary as `relay`.
#[must_use]
pub fn heavy_env(config: &ProyectoConfig) -> (BTreeMap<String, String>, Vec<String>) {
    let (Some(relay), Some(maquina)) = (
        relay_core::entorno::exe_real(),
        relay_core::entorno::agent_relay_dir(),
    ) else {
        return (BTreeMap::new(), Vec::new());
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    heavy_env_con(config, &relay, &maquina, &path)
}

/// [`heavy_env`] with its inputs injected (tests).
#[must_use]
pub fn heavy_env_con(
    config: &ProyectoConfig,
    relay: &Path,
    maquina: &Path,
    path: &std::ffi::OsStr,
) -> (BTreeMap<String, String>, Vec<String>) {
    let Some(heavy) = config.resources.as_ref().and_then(|r| r.heavy.as_ref()) else {
        return (BTreeMap::new(), Vec::new());
    };
    let raiz = maquina.join(SHIMS);
    let limpio: Vec<PathBuf> = std::env::split_paths(path)
        .filter(|d| !d.starts_with(&raiz))
        .collect();
    let mut por_programa: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for comando in &heavy.commands {
        let mut partes = comando.split_whitespace();
        let Some(programa) = partes.next() else {
            continue;
        };
        let prefijo: Vec<&str> = partes.collect();
        por_programa
            .entry(programa.to_string())
            .or_default()
            .insert(prefijo.join(" "));
    }
    let mut digest = std::collections::hash_map::DefaultHasher::new();
    (relay, &por_programa).hash(&mut digest);
    let dir = raiz.join(format!("{:016x}", digest.finish()));
    let mut warnings = Vec::new();
    let mut escritos = 0;
    for (programa, prefijos) in &por_programa {
        // The real program behind the shim: resolved with its
        // extensions too (`cargo` is `cargo.exe` on Windows), or no
        // shim is written and the heavy PATH never lands.
        let Some(real) = relay_core::fs::resolve_program_in_dirs(programa, &limpio) else {
            warnings.push(format!(
                "resources.heavy: {programa:?} not on PATH: runs without a slot"
            ));
            continue;
        };
        let lista: Vec<String> = prefijos.iter().cloned().collect();
        match escribir_shim(&dir, programa, &shim(relay, &real, &lista)) {
            Ok(()) => escritos += 1,
            Err(e) => warnings.push(format!(
                "resources.heavy: shim for {programa:?} not written ({e}): runs without a slot"
            )),
        }
    }
    if escritos == 0 {
        return (BTreeMap::new(), warnings);
    }
    let mut dirs = vec![dir];
    dirs.extend(limpio);
    let Ok(nuevo) = std::env::join_paths(dirs) else {
        return (BTreeMap::new(), warnings);
    };
    let nuevo: OsString = nuevo;
    let mut env = BTreeMap::new();
    env.insert("PATH".to_string(), nuevo.to_string_lossy().into_owned());
    (env, warnings)
}

/// Shell text of one shim: the real binary through `relay recursos slot`.
#[must_use]
pub fn shim(relay: &Path, real: &Path, prefijos: &[String]) -> String {
    format!(
        "#!/bin/sh\n# RESOURCES-SLOTS: heavy calls take a machine slot.\n\
         exec '{}' recursos slot '{}' -- '{}' \"$@\"\n",
        relay.display(),
        prefijos.join("|").replace('\'', ""),
        real.display()
    )
}

fn escribir_shim(dir: &Path, programa: &str, texto: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let ruta = dir.join(programa);
    if std::fs::read_to_string(&ruta).is_ok_and(|t| t == texto) {
        return Ok(());
    }
    let tmp = dir.join(format!(".{programa}.{}", std::process::id()));
    std::fs::write(&tmp, texto)?;
    relay_core::fs::make_executable(&tmp)?;
    std::fs::rename(&tmp, &ruta)
}

/// The user's home: delegates to the single owner
/// [`relay_core::entorno::casa`] (CONS-PRIMITIVAS residual copy, identical
/// `HOME`-or-account-dir rule).
pub(crate) fn home() -> Option<std::path::PathBuf> {
    relay_core::entorno::casa()
}
