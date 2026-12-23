//! The consumer event: the native wake of a consumer (the gate drainer).
//! The lease decision is [`crate::plazos::decidir`]; this module resolves
//! the owner's life, kills an expired live owner, bumps the generation and
//! launches unless an owner is in force.
//!
//! The flock file holds only the owner's pid: one line per take.

use crate::plazos::{decidir, Arriendo, Decision};
use relay_core::entorno::{Criador, Proceso};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const LOG_MAX: usize = 2000;
const LOG_RECORTE_BYTES: u64 = 256 * 1024;
const MARCA_DEV: &str = "relay-dev.json";

/// `<raiz>/.consumidores/<nombre>.<ext>`; creates only the leaf folder.
#[must_use]
pub fn ruta(raiz: &Path, nombre: &str, ext: &str) -> PathBuf {
    let base = raiz.join(".consumidores");
    if raiz.is_dir() {
        let _ = std::fs::create_dir(&base);
    }
    base.join(format!("{nombre}.{ext}"))
}

/// Current local stamp; the single definition lives in
/// `relay_core::tiempo` — this alias stays so the callers pinned to this
/// path (including files with work in flight) keep compiling.
pub use relay_core::tiempo::ahora_iso;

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
pub fn numero(path: &Path, subir: i64) -> i64 {
    let Ok(mut f) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
    else {
        return 0;
    };
    if relay_core::fs::acquire(&f).is_err() {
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
    let mut actual = relay_core::fs::canonical(ruta).ok()?;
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
            let gd = relay_core::fs::canonical(&gd).unwrap_or(gd);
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

/// A detached child just launched: liveness probes, the tree kill ends it.
/// Dropping never kills: the reaper thread in [`proceso::soltar`][relay_core::proceso::soltar]
/// already owns the wait. No OS code here: every line delegates to the
/// single process owner.
pub struct HijoReal {
    pid: u32,
}

impl Proceso for HijoReal {
    fn pid(&self) -> u32 {
        self.pid
    }
    fn viva(&self) -> bool {
        relay_core::proceso::viva_u64(u64::from(self.pid))
    }
    fn matar(&mut self) {
        if let Ok(pid) = i32::try_from(self.pid) {
            // candado-detencion: acepta-sin-prueba: el evento ya terminó; un
            // árbol que sobrevive al SIGKILL no tiene otra salida desde aquí.
            let _ = relay_core::proceso::terminar_arbol(pid);
        }
    }
}

/// Production spawner for the consumer event: `argv` runs detached with the
/// event's environment and directory (TARGET-COMPARTIDO: the caller-resolved
/// env wins). Detach and the reaper live in the single process owner
/// ([`proceso::soltar`][relay_core::proceso::soltar]): no OS code here.
pub struct CriadorReal<'a> {
    /// Environment of the child, under `env_clear`.
    pub env: &'a [(String, String)],
    /// Working directory of the child.
    pub cwd: &'a Path,
}

impl Criador for CriadorReal<'_> {
    type Hijo = HijoReal;
    fn lanzar(&mut self, programa: &str, args: &[&str]) -> Result<HijoReal, String> {
        let mut mando = Command::new(programa);
        mando
            .args(args)
            .env_clear()
            .envs(self.env.iter().cloned())
            .current_dir(self.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        relay_core::proceso::soltar(&mut mando)
            .map(|pid| HijoReal { pid })
            .map_err(|e| e.to_string())
    }
}

/// One consumer event.
pub struct Evento<'a> {
    pub nombre: &'a str,
    pub raiz: &'a Path,
    pub argv: &'a [String],
    pub log: Option<&'a Path>,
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
///
/// `ahora` is the caller-read clock (epoch seconds); the lease-owner probe
/// and cut go through the single process owner, so no OS code lives here.
/// Spawns go through `criador`: production passes [`CriadorReal`], tests the
/// [`FakeSpawner`][relay_core::testkit::FakeSpawner] double (launch count
/// observed, nothing spawned).
pub fn asegurar(e: &Evento, ahora: f64, criador: &mut impl Criador) -> Resultado {
    if !e.raiz.is_dir() {
        return Resultado::RaizInvalida;
    }
    let g = numero(&ruta(e.raiz, e.nombre, "gen"), 1);
    let log = e
        .log
        .map_or_else(|| ruta(e.raiz, e.nombre, "log"), Path::to_path_buf);
    if relay_core::entorno::en_suite() {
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
        let vivo = relay_core::proceso::viva(a.pid);
        (decidir(Some(&a), ahora, vivo), a, vivo)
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
            if relay_core::fs::try_acquire(&f).is_err() {
                linea(&log, &format!("ocupado g={g}"));
                return Resultado::Ocupado(g);
            }
            let _ = f.set_len(0);
            let _ = f.rewind();
            let _ = writeln!(f, "{}", std::process::id());
            guarda = Some(f);
            Resultado::Lanza(g)
        }
        Some((Decision::Vigente, _, _)) => {
            linea(&log, &format!("ocupado g={g}"));
            return Resultado::Ocupado(g);
        }
        Some((Decision::Relevo(causa), a, vivo)) => {
            if vivo && u32::try_from(a.pid).ok() != Some(std::process::id()) {
                relay_core::proceso::senal_suave(a.pid);
            }
            linea(&log, &format!("relevo g={g} ({})", causa.texto()));
            Resultado::Relevo(g, causa.texto())
        }
    };
    // Release the flock before launching: the child takes it.
    drop(guarda);
    let lanzado = match e.argv.split_first() {
        Some((programa, resto)) => {
            let args: Vec<&str> = resto.iter().map(String::as_str).collect();
            criador.lanzar(programa, &args).is_ok()
        }
        None => false,
    };
    if lanzado {
        linea(&log, &format!("lanza g={g}"));
    }
    resultado
}

/// Environment of a gate child: no relay identity and no harness session
/// (IDENTIDAD-NO-SE-HEREDA), whoever queued it. The temporary directory is
/// the machine's when it declares one: each gate starts the next with its
/// own environment, so one caller without `TMPDIR` sent every later gate to
/// a small `/tmp`. The dev env's empty credential helper
/// ([`GIT_EMPTY_HELPER`](crate::lanzador::entorno_dev::GIT_EMPTY_HELPER))
/// stays behind for the same reason: a delivery started the queue without
/// credentials and no later merge could push to main (2026-12-23). A
/// caller's own `GIT_CONFIG_*` passes.
#[must_use]
pub fn entorno_sin_identidad(relay: &Path) -> Vec<(String, String)> {
    entorno_sin_identidad_en(relay, relay_core::entorno::agent_relay_dir().as_deref())
}

/// [`entorno_sin_identidad`] with its machine dir injected (tests).
#[must_use]
pub fn entorno_sin_identidad_en(relay: &Path, maquina: Option<&Path>) -> Vec<(String, String)> {
    let skill = relay.parent().and_then(Path::parent).unwrap_or(relay);
    let mut fuera: Vec<String> = [
        "AGENT_RELAY_BUZON",
        "PM_LINE",
        "AGENT_RELAY_SESION",
        relay_core::identidad::VARIABLE,
    ]
    .iter()
    .map(|v| (*v).to_string())
    .collect();
    for a in crate::firmante::adapters(&crate::firmante::dir_adapters(skill)) {
        fuera.extend(a.variables_sesion);
    }
    let tmp = maquina.and_then(relay_config::tmp_dir_maquina_en);
    if tmp.is_some() {
        fuera.push("TMPDIR".to_string());
    }
    let dev = crate::lanzador::entorno_dev::GIT_EMPTY_HELPER;
    if dev
        .iter()
        .all(|(k, v)| std::env::var(k).is_ok_and(|x| x == *v))
    {
        fuera.extend(dev.iter().map(|(k, _)| (*k).to_string()));
    }
    std::env::vars()
        .filter(|(k, _)| !fuera.contains(k))
        .chain(tmp.map(|t| ("TMPDIR".to_string(), t.display().to_string())))
        .collect()
}
