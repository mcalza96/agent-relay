//! Language-agnostic gate runner: clean environment, per-run output.
//!
//! Ports the execution core of `scripts/gate/runner.py`: commands run
//! with `env_clear` plus an explicit allowlist (`ENTORNO_SUITE`), an
//! isolated `TMPDIR` per run, and a hard timeout that kills the child.
//! No languages here: adapters stay external commands (D6).

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::Error;

/// Variables the suite may inherit; everything else stays outside.
pub const ENTORNO_SUITE: &[&str] = &["PATH", "HOME", "LANG", "LC_ALL", "LC_CTYPE"];

/// Timeout fallback in seconds when the caller passes none.
pub const TOPE_POR_DEFECTO_S: u64 = 900;

/// COLA-UNA-PUERTA: path of the queue row's log. When set, every byte a gate
/// phase prints is appended there as it arrives, so a running gate can be
/// followed instead of showing an empty log until it ends.
pub const EN_VIVO: &str = "RELAY_GATE_EN_VIVO";

/// The live log named by [`EN_VIVO`], opened for append; `None` when unset.
fn en_vivo() -> Option<Arc<Mutex<std::fs::File>>> {
    let ruta = std::env::var_os(EN_VIVO).filter(|v| !v.is_empty())?;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(ruta)
        .ok()
        .map(|f| Arc::new(Mutex::new(f)))
}

/// Appends one line to the live log, if any (a phase header).
pub fn anotar_en_vivo(linea: &str) {
    if let Some(f) = en_vivo() {
        if let Ok(mut f) = f.lock() {
            let _ = writeln!(f, "{linea}");
        }
    }
}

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

/// Live descendants of `raiz` from a `ps` snapshot, breadth-first.
///
/// Empty when `ps` is missing or fails: the caller still kills the direct
/// child, it just cannot sweep grandchildren.
fn descendientes(raiz: i32) -> Vec<i32> {
    let salida = Command::new("ps").args(["-o", "pid=,ppid=", "-A"]).output();
    let Ok(salida) = salida else {
        return Vec::new();
    };
    if !salida.status.success() {
        return Vec::new();
    }
    let mut hijos: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
    for linea in String::from_utf8_lossy(&salida.stdout).lines() {
        let mut partes = linea.split_whitespace();
        let (Some(pid), Some(ppid)) = (partes.next(), partes.next()) else {
            continue;
        };
        let (Ok(pid), Ok(ppid)) = (pid.parse::<i32>(), ppid.parse::<i32>()) else {
            continue;
        };
        hijos.entry(ppid).or_default().push(pid);
    }
    let mut vistos = vec![raiz];
    let mut cola = vec![raiz];
    while let Some(actual) = cola.pop() {
        if let Some(mas) = hijos.get(&actual) {
            for pid in mas {
                if !vistos.contains(pid) {
                    vistos.push(*pid);
                    cola.push(*pid);
                }
            }
        }
    }
    vistos.remove(0);
    vistos
}

/// SIGKILL the child and every live descendant, sweeping until the tree is
/// empty (bounded): no orphans left behind past the timeout. The root goes
/// in the same sweep, so the shell never reports its killed jobs.
fn matar_arbol(raiz: i32) {
    let limite = Instant::now() + Duration::from_secs(2);
    loop {
        let mut objetivos = descendientes(raiz);
        objetivos.push(raiz);
        for pid in objetivos {
            let _ = nix::sys::signal::kill(
                nix::unistd::Pid::from_raw(pid),
                nix::sys::signal::Signal::SIGKILL,
            );
        }
        std::thread::sleep(Duration::from_millis(50));
        if descendientes(raiz).is_empty() || Instant::now() >= limite {
            break;
        }
    }
}

/// Copy `tubo` into `buf` chunk by chunk until EOF.
fn leer_en<R: Read + Send + 'static>(
    tubo: Option<R>,
    buf: Arc<Mutex<Vec<u8>>>,
    eco: Option<Arc<Mutex<std::fs::File>>>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let Some(mut tubo) = tubo else { return };
        let mut trozo = [0u8; 8192];
        loop {
            match tubo.read(&mut trozo) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if let Ok(mut b) = buf.lock() {
                        b.extend_from_slice(&trozo[..n]);
                    }
                    if let Some(Ok(mut f)) = eco.as_ref().map(|e| e.lock()) {
                        let _ = f.write_all(&trozo[..n]);
                    }
                }
            }
        }
    })
}

/// What a reader collected so far, lossily decoded.
fn volcado(buf: &Arc<Mutex<Vec<u8>>>) -> String {
    buf.lock()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

/// Run `argv` with a clean environment and a hard timeout.
///
/// The child inherits only the allowlisted variables from `entorno`,
/// plus `TMPDIR`/`TMP`/`TEMP` pointing at `tmpdir` and every `extra`
/// override. Both streams merge into `salida`. Past the timeout the child
/// and every live descendant die (no orphans) and `expiro` is set; the gate
/// stays red. Only a fully reparented orphan (double fork) outlives the
/// tree kill holding stdout: like the Python runner before it (second
/// `communicate(timeout=5)`, then discard), the output join is bounded and
/// the partial output dropped.
pub fn correr(
    argv: &[String],
    cwd: &std::path::Path,
    entorno: &BTreeMap<String, String>,
    permitir: &[String],
    extra: &BTreeMap<String, String>,
    tmpdir: &std::path::Path,
    tope_s: Option<f64>,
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
    let tope = Duration::from_secs_f64(tope_s.unwrap_or(TOPE_POR_DEFECTO_S as f64).max(0.0));
    let salida_fuera = hijo.stdout.take();
    let salida_error = hijo.stderr.take();
    // GATE-HANG-TRACE: readers append as bytes arrive, so a run killed at the
    // timeout (or one whose orphan keeps the pipe open) still reports what
    // it printed: the hung test is named in the log instead of lost.
    // GATE-LOG-IN-ORDER: both streams append to one buffer as bytes arrive,
    // so a failing phase's stdout (a `cargo fmt --check` diff) sits next to
    // its stderr at the end of the log, not above the whole run's stderr.
    let buf = Arc::new(Mutex::new(Vec::new()));
    let eco = en_vivo();
    let lector_fuera = leer_en(salida_fuera, Arc::clone(&buf), eco.clone());
    let lector_error = leer_en(salida_error, Arc::clone(&buf), eco);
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
                    // The Python runner killed the whole process group
                    // (`start_new_session` + `killpg`); `pre_exec` is
                    // unavailable under `forbid(unsafe_code)`, so the tree
                    // is swept from a `ps` snapshot until empty, then the
                    // direct child falls to `kill` either way.
                    matar_arbol(hijo.id() as i32);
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
    // A setsid child inherits stdout and outlives the tree kill: waiting
    // for EOF would hang the gate. Bound the reader join (like the second
    // `communicate(timeout=5)` before it) and keep what arrived so far.
    // Abandoned readers end when the orphan exits. After a timeout the tree
    // was already swept, so a reader still open is held by such an orphan:
    // drain what is in the pipe briefly instead of 5 s more (TESTS-LENTOS).
    let espera_lectores = if expiro {
        Duration::from_millis(500)
    } else {
        Duration::from_secs(5)
    };
    let limite = Instant::now() + espera_lectores;
    while !(lector_fuera.is_finished() && lector_error.is_finished()) {
        if Instant::now() >= limite {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    if lector_fuera.is_finished() {
        let _ = lector_fuera.join();
    }
    if lector_error.is_finished() {
        let _ = lector_error.join();
    }
    let salida = volcado(&buf);
    Ok(Corrida {
        codigo: estado.code(),
        salida,
        expiro,
    })
}
