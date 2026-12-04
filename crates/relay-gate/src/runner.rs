//! Language-agnostic gate runner: clean environment, per-run output.
//!
//! Ports the execution core of `scripts/gate/runner.py`: commands run
//! with `env_clear` plus an explicit allowlist (`ENTORNO_SUITE`), an
//! isolated `TMPDIR` per run, and a hard timeout that kills the child.
//! No languages here: adapters stay external commands (D6).

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::Error;

/// Variables the suite may inherit; everything else stays outside.
pub const ENTORNO_SUITE: &[&str] = &["PATH", "HOME", "LANG", "LC_ALL", "LC_CTYPE"];

/// Timeout fallback in seconds when the caller passes none.
pub const TOPE_POR_DEFECTO_S: u64 = 900;

/// Outcome of one bounded run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Corrida {
    pub codigo: Option<i32>,
    pub salida: String,
    pub expiro: bool,
}

/// `reemplazado` row left by the gate when the head moved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilaReemplazada {
    pub etapa: String,
    pub resultado: String,
    pub modo: String,
    pub sha: String,
    pub tree: String,
    pub registrado: String,
    pub actual: String,
    pub fallos: Vec<String>,
}

/// Check the recorded head against the observed one.
///
/// `None` when it does not apply or nothing changed; `Some(row)` when it
/// changed. No git here: `tree` arrives resolved.
#[must_use]
pub fn revisar_head(
    registrado: Option<&str>,
    actual: Option<&str>,
    pr: Option<u64>,
    tree: &str,
) -> Option<FilaReemplazada> {
    let (Some(registrado), Some(actual), Some(_)) = (registrado, actual, pr) else {
        return None;
    };
    if registrado.is_empty() || actual.is_empty() || registrado == actual {
        return None;
    }
    Some(FilaReemplazada {
        etapa: "reemplazado".to_string(),
        resultado: "reemplazado".to_string(),
        modo: "reemplazado".to_string(),
        sha: registrado.to_string(),
        tree: tree.to_string(),
        registrado: registrado.to_string(),
        actual: actual.to_string(),
        fallos: Vec::new(),
    })
}

/// Support files are the package, not tests: `__init__`/conftest stems.
///
/// Mirrors `ES_SOPORTE` in the runner: rojo-sin-fix counts them as
/// production, never as the change under test.
#[must_use]
pub fn es_soporte(ruta: &str) -> bool {
    let base = ruta.rsplit('/').next().unwrap_or(ruta);
    let tallo = base.rsplit('.').nth(1).unwrap_or(base);
    tallo == "__init__" || tallo == "conftest"
}

/// Prose is not production: `.md` files never drive the red.
#[must_use]
pub fn es_prosa(ruta: &str) -> bool {
    ruta.ends_with(".md")
}

/// `shlex.quote`: quotes only when the text needs it.
#[must_use]
pub fn citar(texto: &str) -> String {
    let seguro = !texto.is_empty()
        && texto
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"@%+=:,./-_".contains(&b));
    if seguro {
        texto.to_string()
    } else {
        format!("'{}'", texto.replace('\'', "'\\''"))
    }
}

/// Expand a declared `rojo` template: `{tests}` becomes the quoted paths.
#[must_use]
pub fn expandir_plantilla(rutas: &[String], plantilla: &str) -> String {
    let mut ordenadas = rutas.to_vec();
    ordenadas.sort();
    ordenadas.dedup();
    let lista = ordenadas
        .iter()
        .map(|r| citar(r))
        .collect::<Vec<_>>()
        .join(" ");
    plantilla.replace("{tests}", &lista)
}

/// Run `argv` with a clean environment and a hard timeout.
///
/// The child inherits only the allowlisted variables from `entorno`,
/// plus `TMPDIR`/`TMP`/`TEMP` pointing at `tmpdir` and every `extra`
/// override. Both streams merge into `salida`. Past the timeout the
/// child is killed and `expiro` is set; the gate stays red.
pub fn correr(
    argv: &[String],
    cwd: &std::path::Path,
    entorno: &BTreeMap<String, String>,
    permitir: &[String],
    extra: &BTreeMap<String, String>,
    tmpdir: &std::path::Path,
    tope_s: Option<u64>,
) -> Result<Corrida, Error> {
    let (programa, resto) = argv
        .split_first()
        .ok_or_else(|| Error::Payload("correr needs a command".to_string()))?;
    let mut comando = Command::new(programa);
    comando
        .args(resto)
        .current_dir(cwd)
        .env_clear()
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let lista: BTreeSet<&str> = permitir.iter().map(String::as_str).collect();
    for nombre in ENTORNO_SUITE {
        if lista.contains(nombre) {
            if let Some(valor) = entorno.get(*nombre) {
                comando.env(nombre, valor);
            }
        }
    }
    for (k, v) in extra {
        comando.env(k, v);
    }
    let tmp = tmpdir.display().to_string();
    comando
        .env("TMPDIR", &tmp)
        .env("TMP", &tmp)
        .env("TEMP", &tmp);
    let mut hijo = comando.spawn().map_err(|e| Error::Io {
        path: cwd.display().to_string(),
        reason: e.to_string(),
    })?;
    let tope = Duration::from_secs(tope_s.unwrap_or(TOPE_POR_DEFECTO_S).max(1));
    let salida_fuera = hijo.stdout.take();
    let salida_error = hijo.stderr.take();
    let lector_fuera = std::thread::spawn(move || {
        let mut texto = String::new();
        if let Some(mut tubo) = salida_fuera {
            let _ = tubo.read_to_string(&mut texto);
        }
        texto
    });
    let lector_error = std::thread::spawn(move || {
        let mut texto = String::new();
        if let Some(mut tubo) = salida_error {
            let _ = tubo.read_to_string(&mut texto);
        }
        texto
    });
    let inicio = Instant::now();
    let mut expiro = false;
    loop {
        match hijo.try_wait().map_err(|e| Error::Io {
            path: cwd.display().to_string(),
            reason: e.to_string(),
        })? {
            Some(_) => break,
            None => {
                if inicio.elapsed() >= tope {
                    let _ = hijo.kill();
                    expiro = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
    let estado = hijo.wait().map_err(|e| Error::Io {
        path: cwd.display().to_string(),
        reason: e.to_string(),
    })?;
    let mut salida = lector_fuera.join().unwrap_or_default();
    salida.push_str(&lector_error.join().unwrap_or_default());
    Ok(Corrida {
        codigo: estado.code(),
        salida,
        expiro,
    })
}
