//! One code map per launch (LANZADOR-MAPA): the `[mapa]` command of the
//! project config, rendered as `## Mapa del código` in the dev prompt.
//! The same executor also runs `[mapa] alta` (`generar_alta`) when a
//! ticket is registered, printed for whoever wrote its `## Files`.
//!
//! The core names no tool: the command template comes from config and its
//! placeholders (`{titulo}`, `{worktree}`, `{proyecto}`, `{files}` and,
//! for the post-compaction map, `{principal}`) become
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

use relay_config::proyecto::{MapaCfg, StrOLista};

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
    /// Why the map (or, for a partly delivered post-compaction map,
    /// its first omitted command) was omitted (`None` when everything
    /// asked for was included).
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
/// given (the per-file alta runs) and `{principal}` only when `principal`
/// is given (the post-compaction runs); otherwise each stays literal.
fn sustituir(
    comando: &str,
    titulo: &str,
    worktree: &str,
    proyecto: &str,
    files: &[String],
    file: Option<&str>,
    principal: Option<&str>,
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
            let p = match file {
                Some(file) => p.replace("{file}", file),
                None => p,
            };
            match principal {
                Some(principal) => p.replace("{principal}", principal),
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
    sustituir(comando, titulo, worktree, proyecto, files, None, None)
}

/// Program plus argv for one post-compaction run: the launch
/// placeholders plus `{principal}` (the changed file with the most
/// changed lines), all replaced by whole values; `None` without a
/// program.
fn argv_compactacion(
    comando: &str,
    worktree: &str,
    proyecto: &str,
    files: &[String],
    principal: &str,
) -> Option<(String, Vec<String>)> {
    sustituir(
        comando,
        "",
        worktree,
        proyecto,
        files,
        None,
        Some(principal),
    )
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

/// Per-file expansion shared by the launch map ([`generar`]) and the
/// registration map ([`generar_alta`]): a template containing `{file}`
/// runs once per listed file that exists under `raiz`; any other
/// template runs once. Returns the file list to substitute for
/// `{files}` (the existing subset in per-file mode, every listed file
/// otherwise) and one run per invocation (`None` file for the single
/// run).
fn expansiones(comando: &str, files: &[String], raiz: &Path) -> (Vec<String>, Vec<Option<String>>) {
    if comando.contains("{file}") {
        let existentes: Vec<String> = files
            .iter()
            .filter(|f| raiz.join(f.as_str()).is_file())
            .cloned()
            .collect();
        let invocaciones = existentes.iter().map(|f| Some(f.clone())).collect();
        (existentes, invocaciones)
    } else {
        (files.to_vec(), vec![None])
    }
}

/// The map section body for the prompt, or `None` (prompt unchanged).
/// The `[mapa] comando` template(s): one command (a single string)
/// keeps the original behaviour; a list runs every command in order,
/// each stdout in its own block, fail-open per command (a failure
/// omits only that block, like post-compaction). A command with
/// `{file}` runs once per file of the ticket's `## Files` that exists
/// in the worktree (see [`expansiones`]); a file that does not exist
/// is omitted and the measurement names `sin-archivos`. `max_chars`
/// and `timeout_s` cap the total across every run. Never waits past
/// `timeout_s`; the returned measurement always describes the attempt
/// (a partly delivered map names the first omitted command's motive).
/// A missing index needs no probe: the command itself then fails or
/// prints nothing, and fail-open omits the map.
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
    let comandos: Vec<String> = match &cfg.comando {
        StrOLista::Texto(texto) => vec![texto.clone()],
        StrOLista::Lista(lista) => lista.clone(),
    }
    .into_iter()
    .filter(|s| !s.trim().is_empty())
    .collect();
    if comandos.is_empty() {
        return (None, fin("-", 0, Some("vacio")));
    }
    let files = archivos_de(ticket);
    let tope_total = Duration::from_secs(cfg.timeout_s.max(1));
    let max = usize::try_from(cfg.max_chars).unwrap_or(usize::MAX);
    let mut cuerpo = String::new();
    let mut proveedores: Vec<String> = Vec::new();
    let mut motivo_omision: Option<&'static str> = None;
    let mut exitos = 0_usize;
    'comandos: for comando in &comandos {
        let (files_para_args, invocaciones) = expansiones(comando, &files, Path::new(worktree));
        if comando.contains("{file}")
            && (invocaciones.is_empty() || files_para_args.len() != files.len())
            && motivo_omision.is_none()
        {
            motivo_omision = Some("sin-archivos");
        }
        let mut proveedor_comando: Option<String> = None;
        for file in &invocaciones {
            let restante = tope_total.checked_sub(inicio.elapsed());
            let Some(restante) = restante.filter(|d| !d.is_zero()) else {
                if motivo_omision.is_none() {
                    motivo_omision = Some("timeout");
                }
                break 'comandos;
            };
            let Some((programa, args)) = sustituir(
                comando,
                titulo,
                worktree,
                proyecto,
                &files_para_args,
                file.as_deref(),
                None,
            ) else {
                if motivo_omision.is_none() {
                    motivo_omision = Some("vacio");
                }
                continue;
            };
            if proveedor_comando.is_none() {
                proveedores.push(programa.clone());
                proveedor_comando = Some(programa.clone());
            }
            match correr(&programa, &args, worktree, restante) {
                Ok(salida) => {
                    let bloque = salida.trim();
                    if bloque.is_empty() {
                        if motivo_omision.is_none() {
                            motivo_omision = Some("vacio");
                        }
                        continue;
                    }
                    exitos += 1;
                    let separador = if cuerpo.is_empty() { "" } else { "\n\n" };
                    let disponible = max.saturating_sub(cuerpo.chars().count());
                    let trozo: String = format!("{separador}{bloque}")
                        .chars()
                        .take(disponible)
                        .collect();
                    cuerpo.push_str(&trozo);
                }
                Err(motivo) => {
                    if motivo_omision.is_none() {
                        motivo_omision = Some(motivo);
                    }
                }
            }
        }
    }
    let proveedor = if proveedores.is_empty() {
        "-".to_string()
    } else {
        proveedores.join(",")
    };
    if exitos == 0 || cuerpo.trim().is_empty() {
        let motivo = motivo_omision.unwrap_or("vacio");
        return (None, fin(&proveedor, 0, Some(motivo)));
    }
    let chars = cuerpo.chars().count();
    (Some(cuerpo), fin(&proveedor, chars, motivo_omision))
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
    // A list joins its providers with commas; keep them readable as
    // one token like the post-compaction registrar does.
    let proveedor = nombre_proveedor(&medicion.proveedor.replace(',', "-"));
    let linea = match (medicion.motivo, medicion.chars > 0) {
        (None, _) => format!(
            "mapa proveedor={proveedor} chars={} ms={}",
            medicion.chars, medicion.ms
        ),
        (Some(motivo), true) => format!(
            "mapa proveedor={proveedor} chars={} motivo={motivo} ms={}",
            medicion.chars, medicion.ms
        ),
        (Some(motivo), false) => format!(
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

/// Changed-line counts (added + deleted) per file over one git range
/// (`git diff --numstat <args>`); a binary file counts 0, a git failure
/// yields nothing (fail-open is the caller's job).
fn conteos_numstat(worktree: &Path, args: &[&str]) -> Vec<(String, u64)> {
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
    let numero = |campo: &str| -> u64 { campo.trim().parse().unwrap_or(0) };
    let mut conteos = Vec::new();
    for linea in String::from_utf8_lossy(&salida.stdout).lines() {
        let mut campos = linea.splitn(3, '\t');
        let (Some(agregadas), Some(borradas), Some(ruta)) =
            (campos.next(), campos.next(), campos.next())
        else {
            continue;
        };
        let ruta = ruta.trim().to_string();
        if !ruta.is_empty() {
            conteos.push((ruta, numero(agregadas) + numero(borradas)));
        }
    }
    conteos
}

/// Untracked (not ignored) file names in `worktree`; empty on any git
/// failure (fail-open is the caller's job).
fn nombres_sin_seguir(worktree: &Path) -> Vec<String> {
    let salida = Command::new("git")
        .args(["-C", &worktree.to_string_lossy()])
        .args(["ls-files", "--others", "--exclude-standard"])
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

/// The changed file with the most changed lines against `base`
/// (MAPA-COMPACTACION-MCVIEW `{principal}`): the same sources
/// [`archivos_cambiados`] unions — committed diff (`{base}...HEAD`),
/// then uncommitted tracked changes (`HEAD`), then untracked files
/// counted by their line count — summed per file; ties break
/// alphabetically. Empty when nothing changed.
fn archivo_principal(worktree: &Path, base: &str, archivos: &[String]) -> String {
    let mut conteos: std::collections::BTreeMap<String, u64> =
        archivos.iter().map(|a| (a.clone(), 0)).collect();
    for args in [
        vec!["diff", "--numstat", &format!("{base}...HEAD")],
        vec!["diff", "--numstat", "HEAD"],
    ] {
        for (ruta, lineas) in conteos_numstat(worktree, &args) {
            if let Some(total) = conteos.get_mut(&ruta) {
                *total += lineas;
            }
        }
    }
    for ruta in nombres_sin_seguir(worktree) {
        if conteos.contains_key(&ruta) {
            let lineas = std::fs::read(worktree.join(&ruta))
                .map(|bytes| String::from_utf8_lossy(&bytes).lines().count() as u64)
                .unwrap_or(0);
            if let Some(total) = conteos.get_mut(&ruta) {
                *total += lineas;
            }
        }
    }
    let mut mejor: Option<(&String, u64)> = None;
    for (ruta, lineas) in &conteos {
        if mejor.is_none_or(|(_, mejor_lineas)| *lineas > mejor_lineas) {
            mejor = Some((ruta, *lineas));
        }
    }
    mejor.map_or_else(String::new, |(ruta, _)| ruta.clone())
}

/// The post-compaction map section body (MAPA-COMPACTACION): the
/// `[mapa] compactacion` command(s) over the worktree's changed files,
/// cut to a shared `max_chars`/`timeout_s` total, under
/// `## Mapa de lo que ya cambiaste`. One command (a single string) keeps
/// the original behaviour; a list runs every command in order, each
/// stdout in its own block, fail-open per command (a failure omits only
/// that block). Fail-open like [`generar`]: no config, no
/// `compactacion` key, no changed files, a missing program, a failure,
/// a timeout or an empty output all return `None` with the motive in
/// the measurement (a partly delivered map names the first omitted
/// command's motive there too), and the anchor reinjection proceeds
/// exactly as without it. Never waits past the shared `timeout_s`.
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
    let comandos: Vec<String> = match &cfg.compactacion {
        Some(StrOLista::Texto(texto)) => vec![texto.clone()],
        Some(StrOLista::Lista(lista)) => lista.clone(),
        None => Vec::new(),
    }
    .into_iter()
    .filter(|s| !s.trim().is_empty())
    .collect();
    if comandos.is_empty() {
        return (None, fin("-", 0, Some("sin-config"), Vec::new()));
    }
    let archivos = archivos_cambiados(worktree, base);
    if archivos.is_empty() {
        return (None, fin("-", 0, Some("sin-diff"), archivos));
    }
    let principal = archivo_principal(worktree, base, &archivos);
    let proyecto_txt = proyecto.to_string_lossy().to_string();
    let tope_total = Duration::from_secs(cfg.timeout_s.max(1));
    let max = usize::try_from(cfg.max_chars).unwrap_or(usize::MAX);
    let mut cuerpo = String::new();
    let mut proveedores: Vec<String> = Vec::new();
    let mut motivo_omision: Option<&'static str> = None;
    let mut exitos = 0_usize;
    for comando in &comandos {
        let restante = tope_total.checked_sub(inicio.elapsed());
        let Some(restante) = restante.filter(|d| !d.is_zero()) else {
            if motivo_omision.is_none() {
                motivo_omision = Some("timeout");
            }
            break;
        };
        let Some((programa, args)) =
            argv_compactacion(comando, &wt, &proyecto_txt, &archivos, &principal)
        else {
            if motivo_omision.is_none() {
                motivo_omision = Some("vacio");
            }
            continue;
        };
        proveedores.push(programa.clone());
        match correr(&programa, &args, &wt, restante) {
            Ok(salida) => {
                let bloque = salida.trim();
                if bloque.is_empty() {
                    if motivo_omision.is_none() {
                        motivo_omision = Some("vacio");
                    }
                    continue;
                }
                exitos += 1;
                let separador = if cuerpo.is_empty() { "" } else { "\n\n" };
                let disponible = max.saturating_sub(cuerpo.chars().count());
                let trozo: String = format!("{separador}{bloque}")
                    .chars()
                    .take(disponible)
                    .collect();
                cuerpo.push_str(&trozo);
            }
            Err(motivo) => {
                if motivo_omision.is_none() {
                    motivo_omision = Some(motivo);
                }
            }
        }
    }
    let proveedor = if proveedores.is_empty() {
        "-".to_string()
    } else {
        proveedores.join(",")
    };
    if exitos == 0 || cuerpo.trim().is_empty() {
        let motivo = motivo_omision.unwrap_or("vacio");
        return (None, fin(&proveedor, 0, Some(motivo), archivos));
    }
    let chars = cuerpo.chars().count();
    let seccion = format!("## Mapa de lo que ya cambiaste\n\n{cuerpo}");
    (
        Some(seccion),
        fin(&proveedor, chars, motivo_omision, archivos),
    )
}

/// One line per post-compaction attempt in the tick log: session,
/// provider, changed files, chars and time (or why it was omitted).
/// Single line: the provider is restricted to filename characters and
/// the file list to comma-joined names without whitespace.
pub fn registrar_compactacion(root: &Path, sesion: &str, medicion: &Medicion) {
    let proveedor: String = medicion
        .proveedor
        .replace(',', "-")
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
    let linea = match (medicion.motivo, medicion.chars > 0) {
        (None, _) => format!(
            "mapa-compactacion sesion={sesion} proveedor={proveedor} archivos={} chars={} ms={}",
            archivos.join(","),
            medicion.chars,
            medicion.ms
        ),
        (Some(motivo), true) => format!(
            "mapa-compactacion sesion={sesion} proveedor={proveedor} archivos={} chars={} motivo={motivo} ms={}",
            archivos.join(","),
            medicion.chars,
            medicion.ms
        ),
        (Some(motivo), false) => format!(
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
        None,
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
    let (existentes, invocaciones) = expansiones(comando, &files, Path::new(proyecto));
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
    for file in &invocaciones {
        let Some(restante) = tope_total.checked_sub(inicio.elapsed()) else {
            break;
        };
        if restante.is_zero() {
            break;
        }
        let Some((programa, args)) =
            argv_alta(comando, titulo, proyecto, &existentes, file.as_deref())
        else {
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
