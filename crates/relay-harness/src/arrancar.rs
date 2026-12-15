//! Starting a dev CLI and letting go of it at its session id
//! (RUST-91A-LANZADOR): ports `launch._stream_run` and `_detach_reap`.
//!
//! The CLI writes stdout and stderr to files, not pipes: once the session id
//! shows up the launcher returns and the dev keeps writing until EOF, with no
//! SIGPIPE and no draining process (the Python double fork existed only to
//! keep a pipe open). The child gets its own process group so the launcher's
//! group kill never reaches it.

use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The CLI gets this long to print its session id (`_LIMITE_CLI_S`).
pub const LIMITE_CLI: Duration = Duration::from_secs(300);
const PAUSA: Duration = Duration::from_millis(100);

/// Why no session id came out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SinSesion {
    /// stdout and stderr of the CLI, for the quota detector and the notice.
    pub salida: String,
    pub codigo: Option<i32>,
}

/// Lets go of a running child: a reaper thread waits for it, so a dev that
/// ends while the long-lived motor keeps running never lingers as a zombie.
/// A zombie still answers `kill -0`, so its watcher (`lanzar vigia`) and every
/// liveness check would see the dev alive forever (28 zombies and 37 stuck
/// watchers under one motor, 2026-12-15).
fn soltar(mut hijo: std::process::Child) -> u32 {
    let pid = hijo.id();
    std::thread::spawn(move || {
        let _ = hijo.wait();
    });
    pid
}
/// Resolves `programa` against the launcher `PATH` when it names no file:
/// the child starts with a clean environment (`env_clear` below), so the
/// lookup cannot rely on the child's `PATH` and happens here instead.
/// A name with a slash, or one missing from `PATH`, passes through and the
/// spawn reports the original error.
fn resolver(programa: &str) -> std::path::PathBuf {
    if programa.contains('/') {
        return std::path::PathBuf::from(programa);
    }
    std::env::var_os("PATH")
        .and_then(|p| {
            std::env::split_paths(&p)
                .map(|d| d.join(programa))
                .find(|f| f.is_file())
        })
        .unwrap_or_else(|| std::path::PathBuf::from(programa))
}

/// Runs `cmd prompt` in `dir`, stdout to `salida` and stderr to `salida.err`,
/// and returns the first id `sesion` finds in a stdout line with the CLI pid
/// (the dev watcher follows it until it ends).
///
/// `env` is the child's whole environment (DEV-SIN-CREDENCIALES): the
/// child inherits nothing from the launcher beyond what the caller resolved
/// into `env` — resolve that before calling.
pub fn arrancar(
    cmd: &[String],
    prompt: &str,
    dir: &Path,
    salida: &Path,
    env: &[(String, String)],
    sesion: &dyn Fn(&str) -> Option<String>,
    limite: Duration,
) -> Result<(String, u32), SinSesion> {
    let falla = |salida: String| SinSesion {
        salida,
        codigo: None,
    };
    let (programa, args) = cmd
        .split_first()
        .ok_or_else(|| falla("empty command".into()))?;
    let err_ruta = salida.with_extension("err");
    let out = std::fs::File::create(salida).map_err(|e| falla(e.to_string()))?;
    let err = std::fs::File::create(&err_ruta).map_err(|e| falla(e.to_string()))?;
    let ruta = resolver(programa);
    let mut hijo = Command::new(&ruta)
        .args(args)
        .arg(prompt)
        .current_dir(dir)
        .env_clear()
        .envs(env.iter().cloned())
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .process_group(0)
        .spawn()
        .map_err(|e| falla(e.to_string()))?;
    let mut lector = BufReader::new(std::fs::File::open(salida).map_err(|e| falla(e.to_string()))?);
    let mut leido = String::new();
    let mut linea = String::new();
    let inicio = Instant::now();
    loop {
        let terminado = hijo.try_wait().ok().flatten();
        // Read every complete line written so far; a partial one waits.
        loop {
            linea.clear();
            let pos = lector.stream_position().unwrap_or(0);
            match lector.read_line(&mut linea) {
                Ok(n) if n > 0 && (linea.ends_with('\n') || terminado.is_some()) => {
                    leido.push_str(&linea);
                    if let Some(sid) = sesion(linea.trim()) {
                        return Ok((sid, soltar(hijo)));
                    }
                }
                _ => {
                    let _ = lector.seek(SeekFrom::Start(pos));
                    break;
                }
            }
        }
        if let Some(estado) = terminado {
            let err = std::fs::read_to_string(&err_ruta).unwrap_or_default();
            let salida = [leido.trim(), err.trim()]
                .iter()
                .filter(|s| !s.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join("\n");
            return Err(SinSesion {
                salida,
                codigo: estado.code(),
            });
        }
        if inicio.elapsed() >= limite {
            let _ = hijo.kill();
            let _ = hijo.wait();
            return Err(falla(format!("no sessionID in {}s", limite.as_secs())));
        }
        std::thread::sleep(PAUSA);
    }
}
