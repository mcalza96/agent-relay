//! The consumer event (RUST-66 B): ports `core.consumer.asegurar` and its
//! pieces (`ruta`, `negar_desde_dev`, `_relevo`, `_numero`, `_linea`,
//! `candado`) for the native wake of a consumer (the gate drainer). The
//! lease decision is [`crate::plazos::decidir`]; this module resolves the
//! owner's life, kills an expired live owner, bumps the generation and
//! launches unless an owner is in force. The best-effort hooks Python runs
//! (`retomar_pendientes`) take an inbox root; a consumer root under
//! `.sesiones` is none, so they do nothing here and are not ported.
//!
//! The flock file now holds only the owner's pid: Python opens it in
//! append mode, so every take added one more line.

use crate::plazos::{decidir, Arriendo, Decision};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const LOG_MAX: usize = 2000;
const LOG_RECORTE_BYTES: u64 = 256 * 1024;
const MARCA_DEV: &str = "scrum-dev.json";
const ENV_SUITE: &str = "SCRUM_TEST_REPO";

/// `<raiz>/.consumidores/<nombre>.<ext>`; creates only the leaf folder.
#[must_use]
pub fn ruta(raiz: &Path, nombre: &str, ext: &str) -> PathBuf {
    let base = raiz.join(".consumidores");
    if raiz.is_dir() {
        let _ = std::fs::create_dir(&base);
    }
    base.join(format!("{nombre}.{ext}"))
}

/// Local time with offset, as Python's `astimezone().isoformat(timespec="seconds")`.
#[must_use]
pub fn ahora_iso() -> String {
    // Local offset like Python's `astimezone().isoformat(timespec="seconds")`.
    Command::new("date")
        .arg("+%Y-%m-%dT%H:%M:%S%z")
        .output()
        .ok()
        .map(|o| {
            let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if t.len() > 5 {
                let (a, b) = t.split_at(t.len() - 2);
                format!("{a}:{b}")
            } else {
                t
            }
        })
        .unwrap_or_default()
}

/// Appends a timestamped line and trims the log past its cap (best-effort).
pub fn linea(log: &Path, texto: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
    {
        let _ = writeln!(f, "{} {texto}", ahora_iso());
    }
    if std::fs::metadata(log).map_or(true, |m| m.len() <= LOG_RECORTE_BYTES) {
        return;
    }
    if let Ok(t) = std::fs::read_to_string(log) {
        let lineas: Vec<&str> = t.lines().collect();
        if lineas.len() > LOG_MAX {
            let mut cola = lineas[lineas.len() - LOG_MAX..].join("\n");
            cola.push('\n');
            let _ = std::fs::write(log, cola);
        }
    }
}

/// Atomic counter under a short flock: `n + subir`, or 0 on failure.
pub(crate) fn numero(path: &Path, subir: i64) -> i64 {
    let Ok(mut f) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
    else {
        return 0;
    };
    if f.lock().is_err() {
        return 0;
    }
    let mut t = String::new();
    let _ = f.read_to_string(&mut t);
    let n = t.trim().parse::<i64>().unwrap_or(0) + subir;
    let _ = f.set_len(0);
    let _ = f.rewind();
    let _ = write!(f, "{n}");
    n
}

/// Root of the dev worktree holding `ruta`, or `None` (a plain checkout is none).
#[must_use]
pub fn worktree_de_dev(ruta: &Path) -> Option<PathBuf> {
    let mut actual = std::fs::canonicalize(ruta).ok()?;
    loop {
        let git = actual.join(".git");
        if git.is_file() {
            let texto = std::fs::read_to_string(&git).ok()?;
            let gd = texto.lines().next()?.trim().strip_prefix("gitdir:")?.trim();
            if gd.is_empty() {
                return None;
            }
            let gd = if Path::new(gd).is_absolute() {
                PathBuf::from(gd)
            } else {
                actual.join(gd)
            };
            let gd = std::fs::canonicalize(&gd).unwrap_or(gd);
            return gd.join(MARCA_DEV).is_file().then_some(actual);
        }
        if !actual.pop() {
            return None;
        }
    }
}

/// The lease file beside the flock: same name, `.plazo`.
fn ruta_plazo(raiz: &Path, nombre: &str, candado: Option<&Path>) -> PathBuf {
    let base = candado.map_or_else(|| ruta(raiz, nombre, "lock"), Path::to_path_buf);
    let s = base.to_string_lossy();
    PathBuf::from(
        s.strip_suffix(".lock")
            .map_or_else(|| format!("{s}.plazo"), |b| format!("{b}.plazo")),
    )
}

/// Identity of the session that fires the event: a consumer is nobody's,
/// so it never inherits who called it (AGENT_RELAY_BUZON woke the wrong
/// mailbox when it leaked, 2026-11-29).
const IDENTIDAD: &[&str] = &["AGENT_RELAY_BUZON"];

/// The caller's environment minus its identity: what a detached consumer
/// runs with. An empty env (2026-12-09: `inbox lanzar` passed `[]`) left the
/// tick without HOME, PATH and SCRUM_SELF_HOSTED, so every launch a PM
/// asked for refused agent-relay as a consumer project.
#[must_use]
pub fn entorno_heredado() -> Vec<(String, String)> {
    std::env::vars()
        .filter(|(k, _)| !IDENTIDAD.contains(&k.as_str()))
        .collect()
}

/// What a consumer event needs from the machine: doubles answer it in tests.
pub trait Maquina {
    fn ahora(&self) -> f64;
    fn vivo(&self, pid: i32) -> bool;
    fn matar(&self, pid: i32);
    /// Launch `argv` detached in `cwd` with exactly `env`.
    fn lanzar(&self, argv: &[String], env: &[(String, String)], cwd: &Path) -> bool;
    fn yo(&self) -> u32;
}

/// The real machine.
pub struct MaquinaReal;

impl Maquina for MaquinaReal {
    fn ahora(&self) -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
    }
    fn vivo(&self, pid: i32) -> bool {
        pid > 0
            && Command::new("kill")
                .args(["-0", &pid.to_string()])
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
    }
    fn matar(&self, pid: i32) {
        let _ = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .stderr(Stdio::null())
            .status();
    }
    fn lanzar(&self, argv: &[String], env: &[(String, String)], cwd: &Path) -> bool {
        use std::os::unix::process::CommandExt;
        let Some((prog, args)) = argv.split_first() else {
            return false;
        };
        Command::new(prog)
            .args(args)
            .env_clear()
            .envs(env.iter().cloned())
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .is_ok()
    }
    fn yo(&self) -> u32 {
        std::process::id()
    }
}

/// One consumer event.
pub struct Evento<'a> {
    pub nombre: &'a str,
    pub raiz: &'a Path,
    pub argv: &'a [String],
    pub log: Option<&'a Path>,
    pub env: &'a [(String, String)],
    pub candado: Option<&'a Path>,
}

/// What the event did, as the log line says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resultado {
    RaizInvalida,
    Negado(String),
    EnSuite,
    Ocupado(i64),
    Lanza(i64),
    Relevo(i64, &'static str),
}

/// Bumps the generation and launches unless an owner is in force.
pub fn asegurar(e: &Evento, m: &dyn Maquina) -> Resultado {
    if !e.raiz.is_dir() {
        return Resultado::RaizInvalida;
    }
    let g = numero(&ruta(e.raiz, e.nombre, "gen"), 1);
    let log = e
        .log
        .map_or_else(|| ruta(e.raiz, e.nombre, "log"), Path::to_path_buf);
    if std::env::var(ENV_SUITE).is_ok_and(|v| !v.trim().is_empty()) {
        linea(&ruta(e.raiz, e.nombre, "log"), "en suite: no se lanza");
        return Resultado::EnSuite;
    }
    // The code the consumer will run: never a dev worktree's.
    if let Some(wt) = e.argv.first().map(Path::new).and_then(worktree_de_dev) {
        let motivo = format!("negado: código de worktree de dev {}", wt.display());
        linea(&ruta(e.raiz, e.nombre, "log"), &motivo);
        return Resultado::Negado(motivo);
    }
    let plazo = ruta_plazo(e.raiz, e.nombre, e.candado);
    let decision = Arriendo::leer(&plazo).map(|a| {
        let vivo = m.vivo(a.pid);
        (decidir(Some(&a), m.ahora(), vivo), a, vivo)
    });
    let candado = e
        .candado
        .map_or_else(|| ruta(e.raiz, e.nombre, "lock"), Path::to_path_buf);
    let mut guarda = None;
    let resultado = match decision {
        None | Some((Decision::SinArriendo, _, _)) => {
            if let Some(p) = candado.parent() {
                if p.parent().is_some_and(Path::is_dir) {
                    let _ = std::fs::create_dir(p);
                }
            }
            let Ok(mut f) = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&candado)
            else {
                linea(&log, &format!("ocupado g={g}"));
                return Resultado::Ocupado(g);
            };
            if f.try_lock().is_err() {
                linea(&log, &format!("ocupado g={g}"));
                return Resultado::Ocupado(g);
            }
            let _ = f.set_len(0);
            let _ = f.rewind();
            let _ = writeln!(f, "{}", m.yo());
            guarda = Some(f);
            Resultado::Lanza(g)
        }
        Some((Decision::Vigente, _, _)) => {
            linea(&log, &format!("ocupado g={g}"));
            return Resultado::Ocupado(g);
        }
        Some((Decision::Relevo(causa), a, vivo)) => {
            if vivo && u32::try_from(a.pid).ok() != Some(m.yo()) {
                m.matar(a.pid);
            }
            linea(&log, &format!("relevo g={g} ({})", causa.texto()));
            Resultado::Relevo(g, causa.texto())
        }
    };
    // Python releases the flock before launching: the child takes it.
    drop(guarda);
    if m.lanzar(e.argv, e.env, e.raiz) {
        linea(&log, &format!("lanza g={g}"));
    }
    resultado
}
