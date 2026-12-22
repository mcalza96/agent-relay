//! Starting a dev CLI and letting go of it at its session id
//! (RUST-91A-LANZADOR): ports `launch._stream_run` and `_detach_reap`.
//!
//! The CLI writes stdout and stderr to files, not pipes: once the session id
//! shows up the launcher returns and the dev keeps writing until EOF, with no
//! SIGPIPE and no draining process (the Python double fork existed only to
//! keep a pipe open). The child gets its own process group so the launcher's
//! group kill never reaches it.

use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;
use std::process::{Command, Stdio};

use crate::superficie::{Abierta, Superficie};
use std::time::{Duration, Instant};

/// The CLI gets this long to print its session id (`_LIMITE_CLI_S`).
pub const LIMITE_CLI: Duration = Duration::from_secs(300);
const PAUSA: Duration = Duration::from_millis(100);

/// Why no usable session came out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SinSesion {
    /// stdout and stderr of the CLI, for the quota detector and the notice.
    pub salida: String,
    /// The CLI's exit code, when it ended (`None` on the wait limit).
    pub codigo: Option<i32>,
    /// The wait limit passed with the CLI still silent: the service never
    /// answered.
    pub agotado: bool,
    /// The session the CLI opened before dying, when it printed one: the
    /// session exists but never sent a first message.
    pub sesion: Option<String>,
}

impl SinSesion {
    /// The cause when the adapter recognises no sign of its own: a session
    /// that opened and died is a dev failure without a first message, a
    /// silent wait is the service not answering, and anything else is the
    /// process ending on its own.
    #[must_use]
    pub fn causa(&self) -> relay_core::evento::CausaCaida {
        use relay_core::evento::CausaCaida;
        if self.sesion.is_some() {
            CausaCaida::SesionSinMensaje
        } else if self.agotado {
            CausaCaida::ServicioCaido
        } else {
            CausaCaida::ProcesoTerminado
        }
    }
}

/// Markers a CLI prints when what failed is the harness service, not the
/// ticket's code: no listener, a dropped socket, an unavailable API.
const MARCAS_SERVICIO: &[&str] = &[
    "econnrefused",
    "econnreset",
    "connection refused",
    "connection reset",
    "socket hang up",
    "fetch failed",
    "service unavailable",
];

/// Whether `salida` names the harness service as the failure (any adapter's
/// own signs on top of the shared ones). Pure text: the adapter decides.
#[must_use]
pub fn servicio_sin_responder(salida: &str) -> bool {
    let texto = salida.to_lowercase();
    MARCAS_SERVICIO.iter().any(|m| texto.contains(m))
}

/// The cause of `falla`, with `marcas` added to the shared service signs:
/// the one translation every adapter reuses, so a service failure is never
/// read as a dev failure and no adapter repeats the rule.
#[must_use]
pub fn causa_de_lanzamiento(falla: &SinSesion, marcas: &[&str]) -> relay_core::evento::CausaCaida {
    let texto = falla.salida.to_lowercase();
    if servicio_sin_responder(&falla.salida) || marcas.iter().any(|m| texto.contains(m)) {
        relay_core::evento::CausaCaida::ServicioCaido
    } else {
        falla.causa()
    }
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
    arrancar_con(cmd, prompt, dir, salida, env, sesion, None, limite)
}

/// [`arrancar`] for a CLI whose session id is already known from its argv
/// (`conocida`): it returns that id once the child is spawned instead of
/// waiting for a stdout line. grok prints its JSON only when the turn ends.
#[allow(clippy::too_many_arguments)]
pub fn arrancar_con(
    cmd: &[String],
    prompt: &str,
    dir: &Path,
    salida: &Path,
    env: &[(String, String)],
    sesion: &dyn Fn(&str) -> Option<String>,
    conocida: Option<&str>,
    limite: Duration,
) -> Result<(String, u32), SinSesion> {
    let falla = |salida: String| SinSesion {
        salida,
        codigo: None,
        agotado: false,
        sesion: None,
    };
    // The dev harness process starts at low priority (its children inherit
    // it); the gate never goes through here. On Unix the child renices
    // itself before execing the command, so even its earliest forks inherit
    // it; the post-spawn check below only reports when lowering was
    // impossible. Fail-open: the dev still launches and the launcher log
    // notes it.
    let cmd = relay_core::dev_limits::low_priority_argv(cmd);
    let (programa, args) = cmd
        .split_first()
        .ok_or_else(|| falla("empty command".into()))?;
    let err_ruta = relay_core::logs_dev::ruta_err(salida);
    let out = std::fs::File::create(salida).map_err(|e| falla(e.to_string()))?;
    let err = std::fs::File::create(&err_ruta).map_err(|e| falla(e.to_string()))?;
    let ruta = resolver(programa);
    let mut mando = Command::new(&ruta);
    mando
        .args(args)
        .arg(prompt)
        .current_dir(dir)
        .env_clear()
        .envs(env.iter().cloned())
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    // Windows bakes low priority into the spawn; Unix renices above.
    relay_core::dev_limits::apply_spawn_low_priority(&mut mando);
    relay_core::proceso::detach(&mut mando);
    // Last: on macOS it replaces the exec so the agent, not relay, answers
    // for its file access to the privacy prompts.
    relay_core::proceso::responsable_propio(&mut mando, env);
    let hijo = mando.spawn().map_err(|e| falla(e.to_string()))?;
    if let Err(nota) = relay_core::dev_limits::lower_child_priority(hijo.id()) {
        eprintln!("[aviso] dev keeps the launcher priority ({nota}); launching anyway");
    }
    if let Some(sid) = conocida.filter(|s| !s.is_empty()) {
        return Ok((sid.to_string(), soltar(hijo)));
    }
    esperar_sesion(Hijo(hijo), salida, &err_ruta, sesion, limite)
}

/// A process the launcher watches until it prints its session id: its own
/// child, or one a surface hosts (ORCA-ADAPTER).
trait Vigilado {
    /// `Some(code)` once it ended.
    fn terminado(&mut self) -> Option<Option<i32>>;
    fn matar(&mut self);
    /// Lets go of it, returning the pid the dev watcher follows.
    fn soltar(self) -> u32;
}

struct Hijo(std::process::Child);

impl Vigilado for Hijo {
    fn terminado(&mut self) -> Option<Option<i32>> {
        self.0.try_wait().ok().flatten().map(|e| e.code())
    }
    fn matar(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
    fn soltar(self) -> u32 {
        soltar(self.0)
    }
}

/// A process a surface hosts: alive while its pid is, stopped by closing
/// its tab.
struct Hospedado<'a> {
    superficie: &'a dyn Superficie,
    abierta: Abierta,
}

impl Vigilado for Hospedado<'_> {
    fn terminado(&mut self) -> Option<Option<i32>> {
        (!relay_core::proceso::viva_u64(u64::from(self.abierta.pid))).then_some(None)
    }
    fn matar(&mut self) {
        let _ = self.superficie.cerrar(&self.abierta.handle);
    }
    fn soltar(self) -> u32 {
        self.abierta.pid
    }
}

/// Tails `salida` until `sesion` finds an id in a complete stdout line
/// (then lets go of `proceso`), the process ends (its output and code) or
/// `limite` passes (it is stopped).
fn esperar_sesion(
    mut proceso: impl Vigilado,
    salida: &Path,
    err_ruta: &Path,
    sesion: &dyn Fn(&str) -> Option<String>,
    limite: Duration,
) -> Result<(String, u32), SinSesion> {
    let falla = |salida: String| SinSesion {
        salida,
        codigo: None,
        agotado: false,
        sesion: None,
    };
    let mut lector = BufReader::new(std::fs::File::open(salida).map_err(|e| falla(e.to_string()))?);
    let mut leido = String::new();
    let mut linea = String::new();
    let inicio = Instant::now();
    loop {
        let terminado = proceso.terminado();
        // Read every complete line written so far; a partial one waits.
        loop {
            linea.clear();
            let pos = lector.stream_position().unwrap_or(0);
            match lector.read_line(&mut linea) {
                Ok(n) if n > 0 && (linea.ends_with('\n') || terminado.is_some()) => {
                    leido.push_str(&linea);
                    if let Some(sid) = sesion(linea.trim()) {
                        // LANZAMIENTO-SIN-DEV: a session printed by a process
                        // that already ended opened and died without a first
                        // message. Report it with the session and the exit,
                        // instead of trusting an id nobody will ever use.
                        if let Some(codigo) = terminado {
                            let err = std::fs::read_to_string(err_ruta).unwrap_or_default();
                            let salida = [leido.trim(), err.trim()]
                                .iter()
                                .filter(|s| !s.is_empty())
                                .copied()
                                .collect::<Vec<_>>()
                                .join("\n");
                            return Err(SinSesion {
                                salida,
                                codigo,
                                agotado: false,
                                sesion: Some(sid),
                            });
                        }
                        return Ok((sid, proceso.soltar()));
                    }
                }
                _ => {
                    let _ = lector.seek(SeekFrom::Start(pos));
                    break;
                }
            }
        }
        if let Some(codigo) = terminado {
            let err = std::fs::read_to_string(err_ruta).unwrap_or_default();
            let salida = [leido.trim(), err.trim()]
                .iter()
                .filter(|s| !s.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join("\n");
            return Err(SinSesion {
                salida,
                codigo,
                agotado: false,
                sesion: None,
            });
        }
        if inicio.elapsed() >= limite {
            proceso.matar();
            return Err(SinSesion {
                salida: format!("no sessionID in {}s", limite.as_secs()),
                codigo: None,
                agotado: true,
                sesion: None,
            });
        }
        std::thread::sleep(PAUSA);
    }
}

/// How a launch started: the session id, the pid the dev watcher follows
/// and, when a surface hosts it, the receipt record of its tab.
#[derive(Debug, Clone, PartialEq)]
pub struct Arrancado {
    pub sid: String,
    pub pid: u32,
    pub superficie: Option<serde_json::Value>,
}

/// [`arrancar_con`] through `superficie` when one is configured
/// (ORCA-ADAPTER): the same argv, env and prompt run in a visible tab
/// titled `titulo`, stdout still lands in `salida` (and in the tab) and the
/// launcher tails it exactly as for its own child. Fails open: a surface
/// that is unavailable or refuses the tab leaves one `[aviso]` line in the
/// launcher's log and the launch goes direct, as without a surface.
#[allow(clippy::too_many_arguments)]
pub fn arrancar_en(
    superficie: Option<&dyn Superficie>,
    titulo: &str,
    cmd: &[String],
    prompt: &str,
    dir: &Path,
    salida: &Path,
    env: &[(String, String)],
    sesion: &dyn Fn(&str) -> Option<String>,
    conocida: Option<&str>,
    limite: Duration,
) -> Result<Arrancado, SinSesion> {
    let directo = || {
        arrancar_con(cmd, prompt, dir, salida, env, sesion, conocida, limite).map(|(sid, pid)| {
            Arrancado {
                sid,
                pid,
                superficie: None,
            }
        })
    };
    let Some(s) = superficie else {
        return directo();
    };
    if !s.disponible() {
        eprintln!(
            "[aviso] surface {} unavailable; launching {titulo} directly",
            s.nombre()
        );
        return directo();
    }
    let falla = |salida: String| SinSesion {
        salida,
        codigo: None,
        agotado: false,
        sesion: None,
    };
    let cmd = relay_core::dev_limits::low_priority_argv(cmd);
    let Some((programa, args)) = cmd.split_first() else {
        return Err(falla("empty command".into()));
    };
    let argv: Vec<String> = std::iter::once(resolver(programa).to_string_lossy().into_owned())
        .chain(args.iter().cloned())
        .collect();
    let err_ruta = relay_core::logs_dev::ruta_err(salida);
    std::fs::File::create(salida).map_err(|e| falla(e.to_string()))?;
    std::fs::File::create(&err_ruta).map_err(|e| falla(e.to_string()))?;
    let guion = crate::superficie::ruta_guion(salida);
    std::fs::write(
        &guion,
        crate::superficie::guion(&argv, prompt, env, dir, salida, &err_ruta),
    )
    .map_err(|e| falla(e.to_string()))?;
    let abierta = match s.abrir(dir, titulo, &crate::superficie::comando_guion(&guion)) {
        Ok(a) => a,
        Err(e) => {
            eprintln!(
                "[aviso] surface {} refused {titulo} ({e}); launching directly",
                s.nombre()
            );
            return directo();
        }
    };
    let registro = crate::superficie::registro_de_superficie(s, &abierta);
    let proceso = Hospedado {
        superficie: s,
        abierta,
    };
    let (sid, pid) = match conocida.filter(|c| !c.is_empty()) {
        Some(c) => (c.to_string(), proceso.soltar()),
        None => esperar_sesion(proceso, salida, &err_ruta, sesion, limite)?,
    };
    Ok(Arrancado {
        sid,
        pid,
        superficie: Some(registro),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::esperar_sesion;
    use crate::lanzar_opencode::sesion_de_linea;
    use relay_core::evento::CausaCaida;
    use std::time::Duration;

    /// A watched process whose end state is fixed from the start, so a test
    /// never races a real child against the clock.
    struct VigiladoDePrueba {
        terminado: Option<Option<i32>>,
    }

    impl super::Vigilado for VigiladoDePrueba {
        fn terminado(&mut self) -> Option<Option<i32>> {
            self.terminado
        }
        fn matar(&mut self) {
            panic!("a process with its session already readable is never killed");
        }
        fn soltar(self) -> u32 {
            4242
        }
    }

    /// An output file that already holds the session line, and its empty
    /// stderr companion.
    fn salida_con_sesion() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let salida = dir.path().join("dev.out");
        std::fs::write(&salida, "{\"sessionID\":\"ses_efimera\"}\n").unwrap();
        let err = dir.path().join("dev.out.err");
        std::fs::write(&err, "").unwrap();
        (dir, salida, err)
    }

    /// LANZAMIENTO-SIN-DEV: a session printed by a process that already ended
    /// opened and died without a first message: the failure keeps the session
    /// and the exit code instead of trusting an id nobody will use.
    #[test]
    fn a_session_from_an_ended_process_reports_the_session_without_a_message() {
        let (_dir, salida, err) = salida_con_sesion();
        let fallo = esperar_sesion(
            VigiladoDePrueba {
                terminado: Some(Some(4)),
            },
            &salida,
            &err,
            &sesion_de_linea,
            Duration::from_secs(10),
        )
        .unwrap_err();
        assert_eq!(
            (fallo.sesion.as_deref(), fallo.codigo),
            (Some("ses_efimera"), Some(4))
        );
        assert_eq!(fallo.causa(), CausaCaida::SesionSinMensaje);
    }

    /// The other side: with the process still running, the same session line
    /// is handed back with its pid, ready to be watched.
    #[test]
    fn a_session_from_a_running_process_returns_ok_with_the_session() {
        let (_dir, salida, err) = salida_con_sesion();
        let (sid, pid) = esperar_sesion(
            VigiladoDePrueba { terminado: None },
            &salida,
            &err,
            &sesion_de_linea,
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!((sid.as_str(), pid), ("ses_efimera", 4242));
    }
}
