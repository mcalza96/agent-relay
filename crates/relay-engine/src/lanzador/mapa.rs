//! One code map per launch (LANZADOR-MAPA): the `[mapa]` command of the
//! project config, rendered as `## Mapa del código` in the dev prompt.
//! The same executor also runs `[mapa] alta` (`generar_alta`) when a
//! ticket is registered.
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
    /// Uncut chars when the body passed `max_chars` (`None` without a
    /// cut): the `truncado=` measurement and the closing notice name it.
    pub truncado: Option<usize>,
    /// Wall time of the whole attempt, in milliseconds.
    pub ms: u128,
    /// Changed files the post-compaction map ran over (empty for the
    /// launch map, whose files are discovered in the earlier commands'
    /// stdout).
    pub archivos: Vec<String>,
}

/// What one `[mapa] alta` attempt measured: the provider, the files the
/// map was built over, the chars kept (or why the map was omitted) and how
/// long it took. Every registration attempt logs one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MedicionAlta {
    /// Program the `alta` template names (`"-"` without config).
    pub proveedor: String,
    /// Files the map covers: the discovered files the `{file}` runs used
    /// (zero when omitted for lack of files or config).
    pub archivos: usize,
    /// Map chars kept (zero when omitted).
    pub chars: usize,
    /// Why the map was omitted (`None` when printed).
    pub motivo: Option<&'static str>,
    /// Uncut chars when the body passed `max_chars` (`None` without a
    /// cut): the `truncado=` measurement and the closing notice name it.
    pub truncado: Option<usize>,
    /// Wall time of the whole attempt, in milliseconds.
    pub ms: u128,
}

/// Repo-relative paths named in a command stdout, in order of first
/// appearance, without duplicates, keeping only the ones that exist as
/// files under `raiz`. Format-agnostic: a path is a whitespace-separated
/// token that exists as a file, so `crates/x.rs:15` (or `crates/x.rs:`
/// before a `sym:29` token) resolves to `crates/x.rs` by stripping the
/// `:line` suffixes; surrounding quotes, backticks, brackets and trailing
/// punctuation are ignored.
#[must_use]
pub fn archivos_en_salida(salida: &str, raiz: &Path) -> Vec<String> {
    let mut vistos = std::collections::BTreeSet::new();
    let mut orden = Vec::new();
    for bruto in salida.split_whitespace() {
        let mut token = bruto
            .trim()
            .trim_matches(|c| matches!(c, '"' | '\'' | '`' | '(' | '<' | '[' | '{'))
            .trim_end_matches(|c| {
                matches!(
                    c,
                    '"' | '\'' | '`' | ')' | '>' | ']' | '}' | ',' | ';' | '!' | '?' | '.' | ':'
                )
            })
            .trim();
        // Strip a leading `./` left after the quote trim.
        if let Some(sin_punto) = token.strip_prefix("./") {
            token = sin_punto;
        }
        if token.is_empty()
            || token.starts_with('/')
            || token.starts_with('-')
            || token.contains("://")
        {
            continue;
        }
        let mut candidato = token.to_string();
        loop {
            let base = candidato.trim_end_matches(':');
            let normal = base.strip_prefix("./").unwrap_or(base);
            if !normal.is_empty()
                && !normal.starts_with('-')
                && !normal.contains("://")
                && raiz.join(normal).is_file()
            {
                if vistos.insert(normal.to_string()) {
                    orden.push(normal.to_string());
                }
                break;
            }
            match candidato.rfind(':') {
                Some(i) => {
                    if i == 0 {
                        break;
                    }
                    candidato.truncate(i);
                    candidato = candidato
                        .trim_end_matches(|c| {
                            matches!(
                                c,
                                '"' | '\''
                                    | '`'
                                    | ')'
                                    | '>'
                                    | ']'
                                    | '}'
                                    | ','
                                    | ';'
                                    | '!'
                                    | '?'
                                    | '.'
                                    | ':'
                            )
                        })
                        .to_string();
                    if candidato.is_empty() {
                        break;
                    }
                }
                None => break,
            }
        }
    }
    orden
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
/// runs once per discovered file that still exists under `raiz`; any
/// other template runs once. Returns the file list to substitute for
/// `{files}` (the discovered subset in per-file mode, every discovered
/// file otherwise) and one run per invocation (`None` file for the
/// single run).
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

/// Effective file budget of `[mapa]`: `max_archivos` (5 when absent or
/// zero).
fn limite_archivos(cfg: &MapaCfg) -> usize {
    let n = cfg.max_archivos;
    if n == 0 {
        5
    } else {
        usize::try_from(n).unwrap_or(5)
    }
}

/// Extend `descubiertos` (plus `vistos`) with the repo-relative paths
/// named in `salida` that exist under `raiz`, in order of first
/// appearance, up to `tope`.
fn acumular(
    salida: &str,
    raiz: &Path,
    descubiertos: &mut Vec<String>,
    vistos: &mut std::collections::BTreeSet<String>,
    tope: usize,
) {
    if descubiertos.len() >= tope {
        return;
    }
    for archivo in archivos_en_salida(salida, raiz) {
        if descubiertos.len() >= tope {
            break;
        }
        if vistos.insert(archivo.clone()) {
            descubiertos.push(archivo);
        }
    }
}

/// Cut `texto` to `max` chars with a closing notice (MAPA-TOPE-AVISO):
/// the head plus a `[mapa truncado: N de M caracteres]` line naming the
/// chars kept (`N`) of the uncut total (`M`), all within `max`. At or
/// under the top the text comes back unchanged with no uncut total, so
/// the only three cuts (launch, alta, post-compaction) share this one
/// path instead of a silent `take`.
#[must_use]
fn recortar_con_aviso(texto: &str, max: usize) -> (String, Option<usize>) {
    let total = texto.chars().count();
    if total <= max {
        return (texto.to_string(), None);
    }
    if max == 0 {
        return (String::new(), Some(total));
    }
    let mut kept = max;
    loop {
        let linea = format!("[mapa truncado: {kept} de {total} caracteres]");
        if kept + linea.chars().count() < max || kept == 0 {
            let cabeza: String = texto.chars().take(kept).collect();
            return (format!("{cabeza}\n{linea}"), Some(total));
        }
        kept -= 1;
    }
}

/// The map section body for the prompt, or `None` (prompt unchanged).
/// The `[mapa] comando` template(s): one command (a single string)
/// keeps the original behaviour; a list runs every command in order,
/// each stdout in its own block, fail-open per command (a failure
/// omits only that block, like post-compaction). A command with
/// `{file}` runs once per file discovered in the stdout of the earlier
/// commands of the same list (repo-relative paths that exist in the
/// worktree, in order of first appearance, up to `max_archivos`; see
/// [`archivos_en_salida`]); `{files}` is then that discovered subset.
/// With no discovered file the `{file}` command is omitted and the
/// measurement names `sin-archivos`. `max_chars`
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
) -> (Option<String>, Medicion) {
    let inicio = Instant::now();
    let fin = |proveedor: &str,
               chars: usize,
               motivo: Option<&'static str>,
               archivos: Vec<String>,
               truncado: Option<usize>| Medicion {
        proveedor: proveedor.to_string(),
        chars,
        motivo,
        truncado,
        ms: inicio.elapsed().as_millis(),
        archivos,
    };
    let Some(cfg) = cfg else {
        return (None, fin("-", 0, Some("sin-config"), Vec::new(), None));
    };
    let comandos: Vec<String> = match &cfg.comando {
        StrOLista::Texto(texto) => vec![texto.clone()],
        StrOLista::Lista(lista) => lista.clone(),
    }
    .into_iter()
    .filter(|s| !s.trim().is_empty())
    .collect();
    if comandos.is_empty() {
        return (None, fin("-", 0, Some("vacio"), Vec::new(), None));
    }
    let tope_total = Duration::from_secs(cfg.timeout_s.max(1));
    let max = usize::try_from(cfg.max_chars).unwrap_or(usize::MAX);
    let tope_archivos = limite_archivos(cfg);
    let raiz = Path::new(worktree);
    let mut descubiertos: Vec<String> = Vec::new();
    let mut vistos: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut cuerpo = String::new();
    let mut proveedores: Vec<String> = Vec::new();
    let mut motivo_omision: Option<&'static str> = None;
    let mut exitos = 0_usize;
    'comandos: for comando in &comandos {
        let disponibles: Vec<String> = descubiertos.iter().take(tope_archivos).cloned().collect();
        let (files_para_args, invocaciones) = expansiones(comando, &disponibles, raiz);
        if comando.contains("{file}") && invocaciones.is_empty() && motivo_omision.is_none() {
            motivo_omision = Some("sin-archivos");
            continue;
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
                    acumular(&salida, raiz, &mut descubiertos, &mut vistos, tope_archivos);
                    let bloque = salida.trim();
                    if bloque.is_empty() {
                        if motivo_omision.is_none() {
                            motivo_omision = Some("vacio");
                        }
                        continue;
                    }
                    exitos += 1;
                    if !cuerpo.is_empty() {
                        cuerpo.push_str("\n\n");
                    }
                    cuerpo.push_str(bloque);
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
        return (None, fin(&proveedor, 0, Some(motivo), descubiertos, None));
    }
    let (cuerpo, truncado) = recortar_con_aviso(&cuerpo, max);
    let chars = cuerpo.chars().count();
    (
        Some(cuerpo),
        fin(&proveedor, chars, motivo_omision, descubiertos, truncado),
    )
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
/// the map was omitted) and wall time. A cut body also names its uncut
/// total (`truncado=`). Single line: the provider is
/// restricted to filename characters.
pub fn registrar(root: &Path, medicion: &Medicion) {
    // A list joins its providers with commas; keep them readable as
    // one token like the post-compaction registrar does.
    let proveedor = nombre_proveedor(&medicion.proveedor.replace(',', "-"));
    let truncado = medicion
        .truncado
        .map(|t| format!(" truncado={t}"))
        .unwrap_or_default();
    let linea = match (medicion.motivo, medicion.chars > 0) {
        (None, _) => format!(
            "mapa proveedor={proveedor} chars={}{} ms={}",
            medicion.chars, truncado, medicion.ms
        ),
        (Some(motivo), true) => format!(
            "mapa proveedor={proveedor} chars={}{} motivo={motivo} ms={}",
            medicion.chars, truncado, medicion.ms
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
        let salida = relay_core::entorno::entorno_git()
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
    let salida = relay_core::entorno::entorno_git()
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
    let salida = relay_core::entorno::entorno_git()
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
    let fin = |proveedor: &str,
               chars: usize,
               motivo: Option<&'static str>,
               archivos: Vec<String>,
               truncado: Option<usize>| {
        Medicion {
            proveedor: proveedor.to_string(),
            chars,
            motivo,
            truncado,
            ms: inicio.elapsed().as_millis(),
            archivos,
        }
    };
    let Some(cfg) = cfg else {
        return (None, fin("-", 0, Some("sin-config"), Vec::new(), None));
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
        return (None, fin("-", 0, Some("sin-config"), Vec::new(), None));
    }
    let archivos = archivos_cambiados(worktree, base);
    if archivos.is_empty() {
        return (None, fin("-", 0, Some("sin-diff"), archivos, None));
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
                if !cuerpo.is_empty() {
                    cuerpo.push_str("\n\n");
                }
                cuerpo.push_str(bloque);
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
        return (None, fin(&proveedor, 0, Some(motivo), archivos, None));
    }
    let (cuerpo, truncado) = recortar_con_aviso(&cuerpo, max);
    let chars = cuerpo.chars().count();
    let seccion = format!("## Mapa de lo que ya cambiaste\n\n{cuerpo}");
    (
        Some(seccion),
        fin(&proveedor, chars, motivo_omision, archivos, truncado),
    )
}

/// One line per post-compaction attempt in the tick log: session,
/// provider, changed files, chars and time (or why it was omitted).
/// A cut body also names its uncut total (`truncado=`).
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
    let truncado = medicion
        .truncado
        .map(|t| format!(" truncado={t}"))
        .unwrap_or_default();
    let linea = match (medicion.motivo, medicion.chars > 0) {
        (None, _) => format!(
            "mapa-compactacion sesion={sesion} proveedor={proveedor} archivos={} chars={}{} ms={}",
            archivos.join(","),
            medicion.chars,
            truncado,
            medicion.ms
        ),
        (Some(motivo), true) => format!(
            "mapa-compactacion sesion={sesion} proveedor={proveedor} archivos={} chars={}{} motivo={motivo} ms={}",
            archivos.join(","),
            medicion.chars,
            truncado,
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

/// Clock plus spawn behind one seam so tests inject fakes: the
/// production path keeps the wall clock ([`Instant::now`]) and the
/// single executor ([`correr`]), like [`generar_area_con`] injects its
/// program. `generar_alta` is the production entry; `generar_alta_con`
/// takes the seam.
pub trait EntornoAlta {
    /// Current time; production is [`Instant::now`].
    fn current_instant(&self) -> Instant;
    /// Run one map command capped at `tope`, like [`correr`]: the
    /// trimmed stdout, or why the map is omitted.
    fn correr(
        &self,
        programa: &str,
        args: &[String],
        dir: &str,
        tope: Duration,
    ) -> Result<String, &'static str>;
}

/// Production seam: wall clock plus the single executor [`correr`].
pub struct EntornoReal;

impl EntornoAlta for EntornoReal {
    fn current_instant(&self) -> Instant {
        Instant::now()
    }

    fn correr(
        &self,
        programa: &str,
        args: &[String],
        dir: &str,
        tope: Duration,
    ) -> Result<String, &'static str> {
        correr(programa, args, dir, tope)
    }
}

/// The registration map body, or `None` (registration unchanged). One
/// command (a single string) keeps the original behaviour; a list runs
/// every command in order, fail-open per command for discovery but
/// fail-closed on a failed or timed-out run (like before): a run still
/// pending when the budget is spent is never started, and it omits the
/// whole map. A template with `{file}` runs once per file discovered in
/// the stdout of the earlier commands (repo-relative paths that exist in
/// `proyecto`, in order of first appearance, up to `max_archivos`; same
/// rule as [`generar`]); any other template runs once. Without a
/// discovered file the map does not run (`sin-archivos`). `timeout_s`
/// and `max_chars` cap the total across runs. The returned measurement
/// always describes the attempt. Children run in `proyecto`, like the
/// launch map's `{proyecto}` checkout.
///
/// `entorno` is [`EntornoReal`] in production (wall clock, [`correr`]);
/// tests inject a fake clock and a fake spawn.
#[must_use]
pub fn generar_alta_con(
    cfg: Option<&MapaCfg>,
    titulo: &str,
    proyecto: &str,
    entorno: &dyn EntornoAlta,
) -> (Option<String>, MedicionAlta) {
    let inicio = entorno.current_instant();
    let fin = |proveedor: &str,
               archivos: usize,
               chars: usize,
               motivo: Option<&'static str>,
               truncado: Option<usize>|
     -> MedicionAlta {
        MedicionAlta {
            proveedor: proveedor.to_string(),
            archivos,
            chars,
            motivo,
            truncado,
            ms: entorno
                .current_instant()
                .saturating_duration_since(inicio)
                .as_millis(),
        }
    };
    let Some(cfg) = cfg else {
        return (None, fin("-", 0, 0, Some("sin-config"), None));
    };
    let comandos: Vec<String> = match cfg.alta.as_ref() {
        Some(StrOLista::Texto(texto)) => vec![texto.clone()],
        Some(StrOLista::Lista(lista)) => lista.clone(),
        None => Vec::new(),
    }
    .into_iter()
    .filter(|s| !s.trim().is_empty())
    .collect();
    if comandos.is_empty() {
        return (None, fin("-", 0, 0, Some("sin-config"), None));
    }
    let tope_total = Duration::from_secs(cfg.timeout_s.max(1));
    let max = usize::try_from(cfg.max_chars).unwrap_or(usize::MAX);
    let tope_archivos = limite_archivos(cfg);
    let raiz = Path::new(proyecto);
    let mut descubiertos: Vec<String> = Vec::new();
    let mut vistos: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut proveedores: Vec<String> = Vec::new();
    let mut motivo_omision: Option<&'static str> = None;
    let mut cuerpo = String::new();
    for comando in &comandos {
        let disponibles: Vec<String> = descubiertos.iter().take(tope_archivos).cloned().collect();
        if comando.contains("{file}") && disponibles.is_empty() {
            if motivo_omision.is_none() {
                motivo_omision = Some("sin-archivos");
            }
            continue;
        }
        let (files_para_args, invocaciones) = expansiones(comando, &disponibles, raiz);
        let Some((primero, _)) = argv_alta(comando, titulo, proyecto, &files_para_args, None)
        else {
            if motivo_omision.is_none() {
                motivo_omision = Some("vacio");
            }
            return (None, fin("-", descubiertos.len(), 0, motivo_omision, None));
        };
        if proveedores.last().is_none_or(|p| p != &primero) {
            proveedores.push(primero.clone());
        }
        let mut proveedor: String;
        for file in &invocaciones {
            let transcurrido = entorno.current_instant().saturating_duration_since(inicio);
            let Some(restante) = tope_total.checked_sub(transcurrido) else {
                break;
            };
            if restante.is_zero() {
                break;
            }
            let Some((programa, args)) =
                argv_alta(comando, titulo, proyecto, &files_para_args, file.as_deref())
            else {
                return (None, fin("-", descubiertos.len(), 0, Some("vacio"), None));
            };
            proveedor = programa.clone();
            if proveedores.last().is_some_and(|p| p != &proveedor) {
                proveedores.push(proveedor.clone());
            }
            match entorno.correr(&programa, &args, proyecto, restante) {
                Ok(salida) => {
                    acumular(&salida, raiz, &mut descubiertos, &mut vistos, tope_archivos);
                    if !cuerpo.is_empty() {
                        cuerpo.push('\n');
                    }
                    cuerpo.push_str(&salida);
                    if cuerpo.chars().count() >= max {
                        break;
                    }
                }
                Err(motivo) => {
                    return (
                        None,
                        fin(&proveedor, descubiertos.len(), 0, Some(motivo), None),
                    )
                }
            }
        }
    }
    if descubiertos.is_empty() {
        let motivo = motivo_omision.unwrap_or("sin-archivos");
        return (None, fin(&proveedores.join(","), 0, 0, Some(motivo), None));
    }
    let (recorte, truncado) = recortar_con_aviso(&cuerpo, max);
    let recorte = recorte.trim().to_string();
    if recorte.is_empty() {
        let motivo = motivo_omision.unwrap_or("vacio");
        return (
            None,
            fin(
                &proveedores.join(","),
                descubiertos.len(),
                0,
                Some(motivo),
                None,
            ),
        );
    }
    let proveedor = if proveedores.is_empty() {
        "-".to_string()
    } else {
        proveedores.join(",")
    };
    let archivos = descubiertos.len().min(tope_archivos);
    let chars = recorte.chars().count();
    (
        Some(recorte),
        fin(&proveedor, archivos, chars, None, truncado),
    )
}

/// The registration map body, or `None` (registration unchanged), on
/// the production seam: wall clock plus the single executor [`correr`].
/// Tests needing a fake clock or spawn use [`generar_alta_con`].
#[must_use]
pub fn generar_alta(
    cfg: Option<&MapaCfg>,
    titulo: &str,
    proyecto: &str,
) -> (Option<String>, MedicionAlta) {
    generar_alta_con(cfg, titulo, proyecto, &EntornoReal)
}

/// One line the launch log keeps per registration attempt: provider,
/// files covered, chars kept (or why the map was omitted) and wall time.
/// A cut body also names its uncut total (`truncado=`).
pub fn registrar_alta(root: &Path, medicion: &MedicionAlta) {
    let proveedor = nombre_proveedor(&medicion.proveedor);
    let truncado = medicion
        .truncado
        .map(|t| format!(" truncado={t}"))
        .unwrap_or_default();
    let linea = match medicion.motivo {
        None => format!(
            "mapa-alta proveedor={proveedor} archivos={} chars={}{} ms={}",
            medicion.archivos, medicion.chars, truncado, medicion.ms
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

/// Área del encargo (MAPA-AREA-EN-ENCARGO): el núcleo extrae del ticket
/// los objetivos citados (rutas, módulos y símbolos entre backticks),
/// corre `orient` sobre cada uno y agrega la sección `## Mapa del área`
/// al prompt del encargo, con un tope de [`AREA_TOPE_LINEAS`] líneas.
///
/// Fuente: mcview dentro del binario de relay (decisión del dueño,
/// 2026-12-13): el programa se nombra en [`AREA_PROGRAMA`], no en la
/// config, igual para cualquier harness y cualquier usuario. No había
/// puerto previo que reutilizar: el único executor es [`correr`],
/// compartido con el mapa de lanzamiento. `twins` solo cuando el ticket
/// crea código nuevo ([`crea_codigo`]).
///
/// Fallar abierto: sin mcview, con `orient` fallando o pasando
/// [`AREA_TOPE_S`] segundos, el encargo sale sin mapa y con una línea
/// que dice por qué. Nunca bloquea un lanzamiento. El mapa es guía, no
/// alcance: la sección lo dice en una línea y ninguna regla rechaza
/// tocar fuera del mapa.
pub const AREA_PROGRAMA: &str = "mcview";

/// Tope de líneas de la sección `## Mapa del área` (ticket).
pub const AREA_TOPE_LINEAS: usize = 40;

/// Tope del paso completo (todos los `orient` juntos) y de cada `orient`,
/// en segundos (ticket: fallar abierto pasado este tiempo).
pub const AREA_TOPE_S: u64 = 5;

/// Objetivos citados que se orientan por encargo, como máximo (el tope
/// de tiempo manda igual: lo que no alcanza queda fuera).
const AREA_MAX_OBJETIVOS: usize = 8;

/// La guía de una línea que abre la sección: el mapa no es alcance.
const AREA_GUIA: &str = "El mapa es guía, no alcance: puedes tocar fuera de él.";

/// Objetivos citados del ticket: tramos entre backticks sin espacios
/// (rutas como `crates/m/a.rs`, módulos y símbolos como `mod::simbolo`
/// o `registrar`), en orden de aparición y sin duplicados. Una frase
/// citada con espacios no es un objetivo y queda fuera.
#[must_use]
pub fn objetivos_del_ticket(ticket: &str) -> Vec<String> {
    let es_ruta_o_simbolo =
        |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | ':' | '-' | '+' | '@');
    let mut vistos = std::collections::BTreeSet::new();
    let mut objetivos = Vec::new();
    let mut resto = ticket;
    while let Some(ini) = resto.find('`') {
        let tras = &resto[ini + 1..];
        let Some(fin) = tras.find('`') else { break };
        let citado = tras[..fin].trim();
        resto = &tras[fin + 1..];
        if citado.is_empty()
            || citado.len() > 160
            || citado.contains(char::is_whitespace)
            || !citado.chars().all(es_ruta_o_simbolo)
        {
            continue;
        }
        if vistos.insert(citado.to_string()) {
            objetivos.push(citado.to_string());
            if objetivos.len() >= AREA_MAX_OBJETIVOS {
                break;
            }
        }
    }
    objetivos
}

/// Señales de que el ticket crea código nuevo (para pedir `twins`):
/// palabras completas, sin distinguir mayúsculas. Heurística conocida:
/// un «de nuevo» también dispara `twins`; solo agrega parecidos, no
/// tumba nada.
const CREA_SENALES: &[&str] = &[
    "crea", "crear", "creado", "creada", "creados", "creadas", "nuevo", "nueva", "nuevos",
    "nuevas", "agrega", "agregar", "añade", "añadir", "new",
];

/// Si el ticket crea código nuevo: entonces el `orient` pide `twins`,
/// si no va con `--no-twins`.
#[must_use]
pub fn crea_codigo(ticket: &str) -> bool {
    let minus = ticket.to_lowercase();
    CREA_SENALES.iter().any(|s| {
        minus
            .split(|c: char| !c.is_alphanumeric())
            .any(|palabra| palabra == *s)
    })
}

/// What one area-map attempt measured: the objectives cited, the chars
/// kept (or why the map was omitted) and how long it took. Every launch
/// with objectives logs one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MedicionArea {
    /// Program the attempt names (`mcview`, salvo inyección de tests).
    pub proveedor: String,
    /// Cited objectives the attempt ran over.
    pub objetivos: usize,
    /// Map chars kept in the prompt (zero when no section at all).
    pub chars: usize,
    /// Why the map was omitted (`None` when everything asked for
    /// arrived; a partly delivered map still names the first miss here).
    pub motivo: Option<&'static str>,
    /// Wall time of the whole attempt, in milliseconds.
    pub ms: u128,
}

/// Argv de un `orient`: `twins` solo cuando el ticket crea código nuevo.
fn argv_orient(objetivo: &str, twins: bool) -> Vec<String> {
    let mut args = vec!["--orient".to_string(), objetivo.to_string()];
    if !twins {
        args.push("--no-twins".to_string());
    }
    args
}

/// Corta las líneas al tope con aviso en la última: la cabeza más
/// `[mapa del área truncado: N de M líneas]`, todo dentro del tope.
fn recortar_lineas(lineas: Vec<String>, tope: usize) -> Vec<String> {
    if lineas.len() <= tope || tope == 0 {
        return lineas;
    }
    let total = lineas.len();
    let mut cortadas = lineas
        .into_iter()
        .take(tope.saturating_sub(1))
        .collect::<Vec<_>>();
    cortadas.push(format!(
        "[mapa del área truncado: {} de {total} líneas]",
        cortadas.len()
    ));
    cortadas
}

/// La sección `## Mapa del área` del encargo, o `None` (el prompt queda
/// igual). `programa` es [`AREA_PROGRAMA`] en producción; el parámetro
/// existe para que los tests inyecten un stub. `tope_total` acota el
/// paso completo y cada `orient` por separado nunca pasa
/// [`AREA_TOPE_S`].
#[must_use]
pub fn generar_area_con(
    ticket: &str,
    dir: &str,
    programa: &str,
    tope_total: Duration,
    tope_lineas: usize,
) -> (Option<String>, MedicionArea) {
    let inicio = Instant::now();
    let fin = |objetivos: usize, chars: usize, motivo: Option<&'static str>| MedicionArea {
        proveedor: programa.to_string(),
        objetivos,
        chars,
        motivo,
        ms: inicio.elapsed().as_millis(),
    };
    let objetivos = objetivos_del_ticket(ticket);
    if objetivos.is_empty() {
        return (None, fin(0, 0, Some("sin-objetivos")));
    }
    let twins = crea_codigo(ticket);
    let mut bloques: Vec<(String, String)> = Vec::new();
    let mut motivo: Option<&'static str> = None;
    for objetivo in &objetivos {
        let Some(restante) = tope_total.checked_sub(inicio.elapsed()) else {
            if motivo.is_none() {
                motivo = Some("timeout");
            }
            break;
        };
        if restante.is_zero() {
            if motivo.is_none() {
                motivo = Some("timeout");
            }
            break;
        }
        let espera = restante.min(Duration::from_secs(AREA_TOPE_S));
        match correr(programa, &argv_orient(objetivo, twins), dir, espera) {
            Ok(salida) => {
                let cuerpo: Vec<&str> = salida
                    .lines()
                    .map(str::trim_end)
                    .filter(|l| !l.trim().is_empty())
                    .collect();
                if cuerpo.is_empty() {
                    if motivo.is_none() {
                        motivo = Some("vacio");
                    }
                    continue;
                }
                bloques.push((objetivo.clone(), cuerpo.join("\n")));
            }
            Err(m) => {
                if motivo.is_none() {
                    motivo = Some(m);
                }
            }
        }
    }
    if bloques.is_empty() {
        let causa = motivo.unwrap_or("vacio");
        let linea = format!("Mapa del área omitido: motivo={causa}.");
        let chars = linea.chars().count();
        return (Some(linea), fin(objetivos.len(), chars, Some(causa)));
    }
    let mut lineas = vec![AREA_GUIA.to_string()];
    for (objetivo, cuerpo) in &bloques {
        lineas.push(format!("### `{objetivo}`"));
        lineas.extend(cuerpo.lines().map(str::to_string));
    }
    let lineas = recortar_lineas(lineas, tope_lineas.max(2));
    let seccion = lineas.join("\n");
    let chars = seccion.chars().count();
    (Some(seccion), fin(objetivos.len(), chars, motivo))
}

/// La sección `## Mapa del área` con el programa y los topes del ticket.
#[must_use]
pub fn generar_area(ticket: &str, dir: &str) -> (Option<String>, MedicionArea) {
    generar_area_con(
        ticket,
        dir,
        AREA_PROGRAMA,
        Duration::from_secs(AREA_TOPE_S),
        AREA_TOPE_LINEAS,
    )
}

/// One line the launch log keeps per encargo area-map attempt:
/// provider, cited objectives, chars kept and wall time (or why the map
/// was omitted). Single line: the provider is restricted to filename
/// characters.
pub fn registrar_area(root: &Path, medicion: &MedicionArea) {
    let proveedor = nombre_proveedor(&medicion.proveedor);
    let linea = match (medicion.motivo, medicion.chars > 0) {
        (None, _) => format!(
            "mapa-area proveedor={proveedor} objetivos={} chars={} ms={}",
            medicion.objetivos, medicion.chars, medicion.ms
        ),
        (Some(motivo), true) => format!(
            "mapa-area proveedor={proveedor} objetivos={} chars={} motivo={motivo} ms={}",
            medicion.objetivos, medicion.chars, medicion.ms
        ),
        (Some(motivo), false) => format!(
            "mapa-area omitido proveedor={proveedor} objetivos={} motivo={motivo} ms={}",
            medicion.objetivos, medicion.ms
        ),
    };
    crate::consumidor::linea(&super::tick::qdir(root).join(super::tick::TICK_LOG), &linea);
}

/// Index directories a `[mapa] herramientas` list names, by the
/// `.<tool>` convention the checkout keeps them under (`.codegraph`,
/// `.mcview`): the provider list is config, so the core names no tool.
/// Entries that are not a plain tool word are ignored, and the order of
/// first appearance survives duplicates.
#[must_use]
pub fn indices_de(cfg: Option<&MapaCfg>) -> Vec<String> {
    let mut vistos = std::collections::BTreeSet::new();
    cfg.map(|c| c.herramientas.as_slice())
        .unwrap_or_default()
        .iter()
        .map(|h| h.trim().to_lowercase())
        .filter(|h| {
            !h.is_empty()
                && !h.contains('/')
                && !h.contains('\\')
                && !h.contains(char::is_whitespace)
                && vistos.insert(h.clone())
        })
        .map(|h| format!(".{h}"))
        .collect()
}

/// Leaves the code index ready in a dev worktree (CODEGRAPH-SIN-INDICE):
/// clones every index directory the project checkout already has, like new
/// worktrees seed their build dirs. `[mapa] herramientas` decides which
/// ones (no tool is named here), and an index the worktree already holds
/// is never touched. Fail-open: `None` when seeded or nothing to seed,
/// else the one-line reason the launch log keeps.
pub fn sembrar_indices(project: &Path, worktree: &Path) -> Option<String> {
    let config = match relay_config::proyecto::leer(project) {
        Ok(config) => config,
        Err(e) => return Some(format!("unreadable proyecto.toml: {e}")),
    };
    for dir in indices_de(config.mapa.as_ref()) {
        let (src, dst) = (project.join(&dir), worktree.join(&dir));
        if !src.is_dir() || dst.exists() {
            continue;
        }
        match relay_core::fs::clone_dir_cow(&src, &dst) {
            Ok(relay_core::fs::CowClone::Cloned) => {}
            Ok(relay_core::fs::CowClone::Unsupported(reason)) => {
                return Some(format!("copy-on-write unavailable: {reason}"));
            }
            Err(e) => return Some(format!("seed clone of {dir} failed: {e}")),
        }
    }
    None
}
