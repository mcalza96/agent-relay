//! One code map per launch (LANZADOR-MAPA): the `[mapa]` command of the
//! project config, rendered as `## Mapa del código` in the dev prompt.
//!
//! The core names no tool: the command template comes from config and its
//! placeholders (`{titulo}`, `{worktree}`, `{files}`) become whole argv
//! entries, never a shell string. Fail-open: a missing table, a missing
//! program, a failure, a timeout or an empty output all leave the prompt
//! exactly as without a map, and the attempt never waits past `timeout_s`
//! in total (index probe plus command share that single budget).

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

/// Program plus argv with `{titulo}`, `{worktree}` and `{files}` (joined
/// with spaces) replaced by whole values; `None` without a program.
#[must_use]
pub fn argv(
    comando: &str,
    titulo: &str,
    worktree: &str,
    files: &[String],
) -> Option<(String, Vec<String>)> {
    let mut partes = partir(comando).into_iter();
    let programa = partes.next().filter(|p| !p.is_empty())?;
    let unidos = files.join(" ");
    let args = partes
        .map(|p| {
            p.replace("{titulo}", titulo)
                .replace("{worktree}", worktree)
                .replace("{files}", &unidos)
        })
        .collect();
    Some((programa, args))
}

/// Wait for `hijo` until `tope`, polling; on expiry the child is killed.
/// stdout and stderr stay piped for the caller to read.
fn esperar(mut hijo: Child, tope: Duration) -> Result<std::process::Output, &'static str> {
    let limite = Instant::now() + tope;
    loop {
        let estado = hijo.try_wait();
        match estado {
            Err(_) => {
                let _ = hijo.kill();
                let _ = hijo.wait();
                return Err("fallo");
            }
            Ok(Some(_)) => return hijo.wait_with_output().map_err(|_| "fallo"),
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
fn correr(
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
        .stderr(Stdio::null());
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

/// Output markers that affirmatively report a missing index.
const SIN_INDICE: [&str; 3] = ["not initialized", "no index", "not indexed"];

/// Whether `<programa> status` in `dir` affirmatively reports no index.
/// `None` is inconclusive (spawn failure, timeout, non-zero exit): the
/// caller runs the command anyway, fail-open.
fn sonda_indice(programa: &str, dir: &str, tope: Duration) -> Option<bool> {
    let mut mando = Command::new(programa);
    mando
        .arg("status")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if !dir.is_empty() && Path::new(dir).is_dir() {
        mando.current_dir(dir);
    }
    let hijo = mando.spawn().ok()?;
    let salida = esperar(hijo, tope).ok()?;
    if !salida.status.success() {
        return None;
    }
    let mut texto = String::from_utf8_lossy(&salida.stdout).into_owned();
    texto.push_str(&String::from_utf8_lossy(&salida.stderr));
    let baja = texto.to_lowercase();
    Some(SIN_INDICE.iter().any(|m| baja.contains(m)))
}

/// The map section body for the prompt, or `None` (prompt unchanged).
/// Never waits past the single `timeout_s` budget in total; the returned
/// measurement always describes the attempt.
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
    };
    let Some(cfg) = cfg else {
        return (None, fin("-", 0, Some("sin-config")));
    };
    let Some((programa, args)) = argv(&cfg.comando, titulo, worktree, &archivos_de(ticket)) else {
        return (None, fin("-", 0, Some("vacio")));
    };
    let tope = Duration::from_secs(cfg.timeout_s.max(1));
    let restante = || tope.checked_sub(inicio.elapsed()).unwrap_or(Duration::ZERO);
    let mut sin_indice = false;
    let mut con_indice = false;
    for dir in [worktree, proyecto] {
        if dir.is_empty() || restante().is_zero() {
            continue;
        }
        match sonda_indice(&programa, dir, restante()) {
            Some(true) => sin_indice = true,
            Some(false) => {
                con_indice = true;
                break;
            }
            None => {}
        }
    }
    if sin_indice && !con_indice {
        return (None, fin(&programa, 0, Some("sin-indice")));
    }
    if restante().is_zero() {
        return (None, fin(&programa, 0, Some("timeout")));
    }
    let max = usize::try_from(cfg.max_chars).unwrap_or(usize::MAX);
    match correr(&programa, &args, worktree, restante()) {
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

/// One line the launch log keeps per launch: provider, chars kept (or why
/// the map was omitted) and wall time. Single line: the provider is
/// restricted to filename characters.
pub fn registrar(root: &Path, medicion: &Medicion) {
    let proveedor: String = medicion
        .proveedor
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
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
