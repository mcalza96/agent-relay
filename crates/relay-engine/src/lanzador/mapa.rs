//! One code map per launch (LANZADOR-MAPA): the `[mapa]` command of the
//! project config, rendered as `## Mapa del código` in the dev prompt.
//! The same executor also runs `[mapa] alta` (`generar_alta`) when a
//! ticket is registered, printed for whoever wrote its `## Files`.
//!
//! The core names no tool: the command template comes from config and its
//! placeholders (`{titulo}`, `{worktree}`, `{proyecto}`, `{files}`) become
//! whole argv entries, never a shell string. `{proyecto}` is the project
//! checkout (where a checkout-wide index lives), unlike `{worktree}`, the
//! per-request tree that usually has none. Fail-open: a missing table, a missing
//! program, a failure, a timeout or an empty output all leave the prompt
//! exactly as without a map, and the attempt never waits past `timeout_s`.
//! Output pipes drain on threads while the child runs, so a map larger
//! than the pipe buffer still arrives instead of stalling to the timeout.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use relay_config::proyecto::MapaCfg;

/// Longest map body kept in the prompt, in chars, when the table omits it.
pub const MAX_CHARS: u64 = 4000;
/// Hardest wait for the whole attempt, in seconds, when the table omits it.
pub const TIMEOUT_S: u64 = 15;

/// What one map attempt measured: the provider, the chars kept (or why the
/// map was omitted) and how long it took. Every launch logs one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Medicion {
    /// Program the command template names (`"-"` without `[mapa]`).
    pub proveedor: String,
    /// Map chars kept in the prompt (zero when omitted).
    pub chars: usize,
    /// Why the map was omitted (`None` when included).
    pub motivo: Option<&'static str>,
    /// Wall time of the whole attempt, in milliseconds.
    pub ms: u128,
    /// Changed files the post-compaction map ran over (empty for the
    /// launch map, whose files come from the ticket).
    pub archivos: Vec<String>,
}

/// What one `[mapa] alta` attempt measured: the provider, the Files the
/// map was built over, the chars kept (or why the map was omitted) and how
/// long it took. Every registration attempt logs one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MedicionAlta {
    /// Program the `alta` template names (`"-"` without config).
    pub proveedor: String,
    /// Files the map covers: the existing ones in per-file (`{file}`) mode,
    /// every listed one in single-run mode (zero when omitted for lack of
    /// Files or config).
    pub archivos: usize,
    /// Map chars kept (zero when omitted).
    pub chars: usize,
    /// Why the map was omitted (`None` when printed).
    pub motivo: Option<&'static str>,
    /// Wall time of the whole attempt, in milliseconds.
    pub ms: u128,
}

/// Ticket paths under `## Files`: bullet or bare lines until the next
/// `## ` heading; backticks stripped.
#[must_use]
pub fn archivos_de(ticket: &str) -> Vec<String> {
    let mut files = Vec::new();
    let mut dentro = false;
    for linea in ticket.lines() {
        let recorte = linea.trim();
        if let Some(titulo) = recorte.strip_prefix("## ") {
            dentro = titulo.trim() == "Files";
            continue;
        }
        if !dentro {
            continue;
        }
        let ruta = recorte
            .strip_prefix("- ")
            .or_else(|| recorte.strip_prefix("* "))
            .unwrap_or(recorte);
        let ruta = ruta.trim().trim_matches('`').trim();
        if !ruta.is_empty() {
            files.push(ruta.to_string());
        }
    }
    files
}

/// Split a command template into argv honoring single and double quotes.
/// An unterminated quote runs to the end; empty input yields no argv.
#[must_use]
pub fn partir(comando: &str) -> Vec<String> {
    let mut partes = Vec::new();
    let mut actual = String::new();
    let mut comilla: Option<char> = None;
    let mut en_palabra = false;
    for c in comando.chars() {
        match comilla {
            Some(q) if c == q => comilla = None,
            Some(_) => actual.push(c),
            None => match c {
                '\'' | '"' => {
                    comilla = Some(c);
                    en_palabra = true;
                }
                c if c.is_whitespace() => {
                    if en_palabra {
                        partes.push(std::mem::take(&mut actual));
                        en_palabra = false;
                    }
                }
                _ => {
                    actual.push(c);
                    en_palabra = true;
                }
            },
        }
    }
    if en_palabra {
        partes.push(actual);
    }
    partes
}

/// Program plus argv with every placeholder replaced by whole values;
/// `None` without a program. `{file}` is replaced only when `file` is
/// given (the per-file alta runs); otherwise it stays literal.
fn sustituir(
    comando: &str,
    titulo: &str,
    worktree: &str,
    proyecto: &str,
    files: &[String],
    file: Option<&str>,
) -> Option<(String, Vec<String>)> {
    let mut partes = partir(comando).into_iter();
    let programa = partes.next().filter(|p| !p.is_empty())?;
    let unidos = files.join(" ");
    let args = partes
        .map(|p| {
            let p = p
                .replace("{titulo}", titulo)
                .replace("{worktree}", worktree)
                .replace("{proyecto}", proyecto)
                .replace("{files}", &unidos);
            match file {
                Some(file) => p.replace("{file}", file),
                None => p,
            }
        })
        .collect();
    Some((programa, args))
}

/// Program plus argv with `{titulo}`, `{worktree}`, `{proyecto}` and
/// `{files}` (joined with spaces) replaced by whole values; `None`
/// without a program.
#[must_use]
pub fn argv(
    comando: &str,
    titulo: &str,
    worktree: &str,
    proyecto: &str,
    files: &[String],
) -> Option<(String, Vec<String>)> {
    sustituir(comando, titulo, worktree, proyecto, files, None)
}

/// Wait for `hijo` until `tope`, draining both pipes on threads while the
/// child runs: an output larger than the pipe buffer must not stall the
/// child to the timeout. On expiry the child is killed and `timeout` is
/// reported; the drain threads end alone when the pipes close.
fn esperar(mut hijo: Child, tope: Duration) -> Result<std::process::Output, &'static str> {
    fn drenar<T: std::io::Read + Send + 'static>(mut tubo: T) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = tubo.read_to_end(&mut buf);
            buf
        })
    }
    let salida_hilo = hijo.stdout.take().map(drenar);
    let error_hilo = hijo.stderr.take().map(drenar);
    let limite = Instant::now() + tope;
    loop {
        match hijo.try_wait() {
            Err(_) => {
                let _ = hijo.kill();
                let _ = hijo.wait();
                return Err("fallo");
            }
            Ok(Some(estado)) => {
                let stdout = salida_hilo
                    .map(|h| h.join().unwrap_or_default())
                    .unwrap_or_default();
                let stderr = error_hilo
                    .map(|h| h.join().unwrap_or_default())
                    .unwrap_or_default();
                return Ok(std::process::Output {
                    status: estado,
                    stdout,
                    stderr,
                });
            }
            Ok(None) => {
                if Instant::now() >= limite {
                    let _ = hijo.kill();
                    let _ = hijo.wait();
                    return Err("timeout");
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// Spawn without a shell, stdin nulled, capped at `tope`: the trimmed
/// stdout, or why the map is omitted. `dir` pins the child only when it is
/// a directory; otherwise the child inherits this process's directory.
/// `pub(crate)` so the exploration query (MAPA-EXPLORACION) reuses this
/// one drain-and-timeout path instead of duplicating it.
pub(crate) fn correr(
    programa: &str,
    args: &[String],
    dir: &str,
    tope: Duration,
) -> Result<String, &'static str> {
    let mut mando = Command::new(programa);
    mando
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if !dir.is_empty() && Path::new(dir).is_dir() {
        mando.current_dir(dir);
    }
    let hijo = mando.spawn().map_err(|_| "sin-programa")?;
    let salida = esperar(hijo, tope)?;
    if !salida.status.success() {
        return Err("fallo");
    }
    let texto = String::from_utf8_lossy(&salida.stdout).trim().to_string();
    if texto.is_empty() {
        return Err("vacio");
    }
    Ok(texto)
}

/// Spawn like [`correr`] but keep the exit code and accept empty
/// output (MAPA-PREPARAR initialization commands may print nothing):
/// `Ok(rc)`, or why it never finished (`sin-programa`, `timeout`,
/// `fallo`). Output is drained and discarded, so a chatty child
/// cannot stall on a full pipe.
pub(crate) fn correr_rc(
    programa: &str,
    args: &[String],
    dir: &str,
    tope: Duration,
) -> Result<i32, &'static str> {
    let mut mando = Command::new(programa);
    mando
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if !dir.is_empty() && Path::new(dir).is_dir() {
        mando.current_dir(dir);
    }
    let hijo = mando.spawn().map_err(|_| "sin-programa")?;
    let salida = esperar(hijo, tope)?;
    Ok(salida.status.code().unwrap_or(-1))
}

/// The map section body for the prompt, or `None` (prompt unchanged).
/// Never waits past `timeout_s`; the returned measurement always
/// describes the attempt. A missing index needs no probe: the command
/// itself then fails or prints nothing, and fail-open omits the map.
#[must_use]
pub fn generar(
    cfg: Option<&MapaCfg>,
    titulo: &str,
    worktree: &str,
    proyecto: &str,
    ticket: &str,
) -> (Option<String>, Medicion) {
    let inicio = Instant::now();
    let fin = |proveedor: &str, chars: usize, motivo: Option<&'static str>| Medicion {
        proveedor: proveedor.to_string(),
        chars,
        motivo,
        ms: inicio.elapsed().as_millis(),
        archivos: Vec::new(),
    };
    let Some(cfg) = cfg else {
        return (None, fin("-", 0, Some("sin-config")));
    };
    let Some((programa, args)) = argv(
        &cfg.comando,
        titulo,
        worktree,
        proyecto,
        &archivos_de(ticket),
    ) else {
        return (None, fin("-", 0, Some("vacio")));
    };
    let tope = Duration::from_secs(cfg.timeout_s.max(1));
    let max = usize::try_from(cfg.max_chars).unwrap_or(usize::MAX);
    match correr(&programa, &args, worktree, tope) {
        Ok(salida) => {
            let recorte: String = salida.chars().take(max).collect();
            if recorte.is_empty() {
                return (None, fin(&programa, 0, Some("vacio")));
            }
            let chars = recorte.chars().count();
            (Some(recorte), fin(&programa, chars, None))
        }
        Err(motivo) => (None, fin(&programa, 0, Some(motivo))),
    }
}

/// Provider name restricted to filename characters, so a measurement
/// line stays a single line.
fn nombre_proveedor(proveedor: &str) -> String {
    proveedor
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect()
}

/// One line the launch log keeps per launch: provider, chars kept (or why
/// the map was omitted) and wall time. Single line: the provider is
/// restricted to filename characters.
pub fn registrar(root: &Path, medicion: &Medicion) {
    let proveedor = nombre_proveedor(&medicion.proveedor);
    let linea = match medicion.motivo {
        None => format!(
            "mapa proveedor={proveedor} chars={} ms={}",
            medicion.chars, medicion.ms
        ),
        Some(motivo) => format!(
            "mapa omitido proveedor={proveedor} motivo={motivo} ms={}",
            medicion.ms
        ),
    };
    crate::consumidor::linea(&super::tick::qdir(root).join(super::tick::TICK_LOG), &linea);
}

/// Files a worktree changed against `base`: committed diff
/// (`{base}...HEAD`), then uncommitted tracked changes (`HEAD`), then
/// untracked files, deduplicated in first-seen order. Any git failure
/// yields an empty list (fail-open is the caller's job).
#[must_use]
pub fn archivos_cambiados(worktree: &Path, base: &str) -> Vec<String> {
    fn nombres(worktree: &Path, args: &[&str]) -> Vec<String> {
        let salida = Command::new("git")
            .args(["-C", &worktree.to_string_lossy()])
            .args(args)
            .stdin(Stdio::null())
            .output();
        let Ok(salida) = salida else {
            return Vec::new();
        };
        if !salida.status.success() {
            return Vec::new();
        }
        String::from_utf8_lossy(&salida.stdout)
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect()
    }
    let mut vistos = std::collections::BTreeSet::new();
    let mut archivos = Vec::new();
    for args in [
        vec!["diff", "--name-only", &format!("{base}...HEAD")],
        vec!["diff", "--name-only", "HEAD"],
        vec!["ls-files", "--others", "--exclude-standard"],
    ] {
        for nombre in nombres(worktree, &args) {
            if vistos.insert(nombre.clone()) {
                archivos.push(nombre);
            }
        }
    }
    archivos
}

/// The post-compaction map section body (MAPA-COMPACTACION): the
/// `[mapa] compactacion` command over the worktree's changed files,
/// cut to `max_chars`, under `## Mapa de lo que ya cambiaste`. Fail-open
/// like [`generar`]: no config, no `compactacion` key, no changed
/// files, a missing program, a failure, a timeout or an empty output
/// all return `None` with the motive in the measurement, and the
/// anchor reinjection proceeds exactly as without it. Never waits past
/// `timeout_s`.
#[must_use]
pub fn tras_compactar(
    cfg: Option<&MapaCfg>,
    worktree: &Path,
    proyecto: &Path,
    base: &str,
) -> (Option<String>, Medicion) {
    let inicio = Instant::now();
    let wt = worktree.to_string_lossy().to_string();
    let fin =
        |proveedor: &str, chars: usize, motivo: Option<&'static str>, archivos: Vec<String>| {
            Medicion {
                proveedor: proveedor.to_string(),
                chars,
                motivo,
                ms: inicio.elapsed().as_millis(),
                archivos,
            }
        };
    let Some(cfg) = cfg else {
        return (None, fin("-", 0, Some("sin-config"), Vec::new()));
    };
    let Some(comando) = cfg.compactacion.as_deref().filter(|s| !s.trim().is_empty()) else {
        return (None, fin("-", 0, Some("sin-config"), Vec::new()));
    };
    let archivos = archivos_cambiados(worktree, base);
    if archivos.is_empty() {
        return (None, fin("-", 0, Some("sin-diff"), archivos));
    }
    let Some((programa, args)) = argv(comando, "", &wt, &proyecto.to_string_lossy(), &archivos)
    else {
        return (None, fin("-", 0, Some("vacio"), archivos));
    };
    let tope = Duration::from_secs(cfg.timeout_s.max(1));
    let max = usize::try_from(cfg.max_chars).unwrap_or(usize::MAX);
    match correr(&programa, &args, &wt, tope) {
        Ok(salida) => {
            let recorte: String = salida.chars().take(max).collect();
            if recorte.trim().is_empty() {
                return (None, fin(&programa, 0, Some("vacio"), archivos));
            }
            let chars = recorte.chars().count();
            let seccion = format!("## Mapa de lo que ya cambiaste\n\n{recorte}");
            (Some(seccion), fin(&programa, chars, None, archivos))
        }
        Err(motivo) => (None, fin(&programa, 0, Some(motivo), archivos)),
    }
}

/// One line per post-compaction attempt in the tick log: session,
/// provider, changed files, chars and time (or why it was omitted).
/// Single line: the provider is restricted to filename characters and
/// the file list to comma-joined names without whitespace.
pub fn registrar_compactacion(root: &Path, sesion: &str, medicion: &Medicion) {
    let proveedor: String = medicion
        .proveedor
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
    let sesion: String = sesion
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .replace(',', "-");
    let archivos: Vec<String> = medicion
        .archivos
        .iter()
        .map(|a| {
            a.chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .replace(',', "-")
        })
        .collect();
    let linea = match medicion.motivo {
        None => format!(
            "mapa-compactacion sesion={sesion} proveedor={proveedor} archivos={} chars={} ms={}",
            archivos.join(","),
            medicion.chars,
            medicion.ms
        ),
        Some(motivo) => format!(
            "mapa-compactacion omitido sesion={sesion} proveedor={proveedor} archivos={} motivo={motivo} ms={}",
            archivos.join(","),
            medicion.ms
        ),
    };
    crate::consumidor::linea(&super::tick::qdir(root).join(super::tick::TICK_LOG), &linea);
}

/// Program plus argv for one `[mapa] alta` run: the launch placeholders
/// plus `{file}` (the current file, or empty in single-run mode), all
/// replaced by whole values; `None` without a program. There is no
/// per-request worktree at registration: `{worktree}` is the proyecto
/// checkout itself, where the child also runs.
fn argv_alta(
    comando: &str,
    titulo: &str,
    proyecto: &str,
    files: &[String],
    file: Option<&str>,
) -> Option<(String, Vec<String>)> {
    sustituir(
        comando,
        titulo,
        proyecto,
        proyecto,
        files,
        Some(file.unwrap_or("")),
    )
}

/// The registration map body for a ticket that already lists `## Files`,
/// or `None` (registration unchanged). A template with `{file}` runs once
/// per listed file that exists in `proyecto`; any other template runs
/// once. `timeout_s` and `max_chars` cap the total across runs: a run
/// still pending when the budget is spent is never started, and a failed
/// or timed-out run omits the whole map. The returned measurement always
/// describes the attempt. Children run in `proyecto`, like the launch
/// map's `{proyecto}` checkout.
#[must_use]
pub fn generar_alta(
    cfg: Option<&MapaCfg>,
    titulo: &str,
    proyecto: &str,
    ticket: &str,
) -> (Option<String>, MedicionAlta) {
    let inicio = Instant::now();
    let fin = |proveedor: &str,
               archivos: usize,
               chars: usize,
               motivo: Option<&'static str>|
     -> MedicionAlta {
        MedicionAlta {
            proveedor: proveedor.to_string(),
            archivos,
            chars,
            motivo,
            ms: inicio.elapsed().as_millis(),
        }
    };
    let files = archivos_de(ticket);
    let Some(cfg) = cfg else {
        return (None, fin("-", 0, 0, Some("sin-config")));
    };
    let Some(comando) = cfg.alta.as_deref().filter(|s| !s.trim().is_empty()) else {
        return (None, fin("-", 0, 0, Some("sin-config")));
    };
    if files.is_empty() {
        return (None, fin("-", 0, 0, Some("sin-archivos")));
    }
    let por_archivo = comando.contains("{file}");
    let existentes: Vec<String> = if por_archivo {
        files
            .iter()
            .filter(|f| Path::new(proyecto).join(f.as_str()).is_file())
            .cloned()
            .collect()
    } else {
        files.clone()
    };
    if existentes.is_empty() {
        return (None, fin("-", 0, 0, Some("sin-archivos")));
    }
    let Some((primero, _)) = argv_alta(comando, titulo, proyecto, &existentes, None) else {
        return (None, fin("-", 0, 0, Some("vacio")));
    };
    let tope_total = Duration::from_secs(cfg.timeout_s.max(1));
    let max = usize::try_from(cfg.max_chars).unwrap_or(usize::MAX);
    let archivos = existentes.len();
    let mut proveedor = primero;
    let mut cuerpo = String::new();
    let invocaciones: Vec<Option<&str>> = if por_archivo {
        existentes.iter().map(|f| Some(f.as_str())).collect()
    } else {
        vec![None]
    };
    for file in invocaciones {
        let Some(restante) = tope_total.checked_sub(inicio.elapsed()) else {
            break;
        };
        if restante.is_zero() {
            break;
        }
        let Some((programa, args)) = argv_alta(comando, titulo, proyecto, &existentes, file) else {
            return (None, fin("-", archivos, 0, Some("vacio")));
        };
        proveedor = programa.clone();
        match correr(&programa, &args, proyecto, restante) {
            Ok(salida) => {
                if !cuerpo.is_empty() {
                    cuerpo.push('\n');
                }
                cuerpo.push_str(&salida);
                if cuerpo.chars().count() >= max {
                    break;
                }
            }
            Err(motivo) => return (None, fin(&proveedor, archivos, 0, Some(motivo))),
        }
    }
    let recorte: String = cuerpo.chars().take(max).collect();
    let recorte = recorte.trim().to_string();
    if recorte.is_empty() {
        return (None, fin(&proveedor, archivos, 0, Some("vacio")));
    }
    let chars = recorte.chars().count();
    (Some(recorte), fin(&proveedor, archivos, chars, None))
}

/// One line the launch log keeps per registration attempt: provider,
/// Files covered, chars kept (or why the map was omitted) and wall time.
pub fn registrar_alta(root: &Path, medicion: &MedicionAlta) {
    let proveedor = nombre_proveedor(&medicion.proveedor);
    let linea = match medicion.motivo {
        None => format!(
            "mapa-alta proveedor={proveedor} archivos={} chars={} ms={}",
            medicion.archivos, medicion.chars, medicion.ms
        ),
        Some(motivo) => format!(
            "mapa-alta omitido proveedor={proveedor} archivos={} motivo={motivo} ms={}",
            medicion.archivos, medicion.ms
        ),
    };
    let dir = super::tick::qdir(root);
    let _ = std::fs::create_dir_all(&dir);
    crate::consumidor::linea(&dir.join(super::tick::TICK_LOG), &linea);
}
