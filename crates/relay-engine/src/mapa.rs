//! Exploration map on demand (MAPA-EXPLORACION): when a dev session
//! explores blind — many reads in a row without an edit — the core runs
//! the project's `[mapa] consulta` once per streak and hands the text
//! back through the adapter.
//!
//! The core names no tool: the query template comes from config with
//! `{q}` and `{worktree}` placeholders substituted as whole argv entries,
//! never through a shell. Fail-open everywhere: no config, no program, a
//! failure, a timeout or an empty output all yield nothing and the caller
//! prints nothing and exits 0.
//!
//! The streak itself is one small JSON file per session in the state
//! directory the CLI resolves (`AGENT_RELAY_MAPA_DIR`, else
//! `~/.agent-relay/mapa-racha`): each `relay mapa racha` call is a fresh
//! process, so the count lives on disk. An edit resets it; the query
//! answers once per streak.
//!
//! Duplicate warning at delivery (MAPA-DUPLICADOS-ENTREGA): `entregar`
//! runs the `[mapa] duplicados` command of the project config over the
//! dev's diff and leaves its lines in the delivery report under
//! `## Posibles duplicados`. It is a warning, never a refusal: the gate
//! gains no new check and the PM decides. MAPA-FIRMA-PO copies that
//! section (or the fail-open line's motive, as `sin mapa de duplicados
//! (motivo)`) into the signature encargo and the delivery notice to the
//! PM via [`bloque_del_reporte`], without re-running the command.
//!
//! The core names no tool: the command template comes from config and
//! `{worktree}`/`{base}` become whole argv entries, never a shell string
//! (the spawn/wait/pipe draining is `lanzador::mapa::correr`, shared with
//! the launch map). Fail-open: a missing table or key, a missing program,
//! a failure, a timeout or an empty output all append one
//! `Duplicados no revisados: motivo=…` line to the report instead of the
//! section, and the delivery proceeds exactly as without this step.
//! Every run leaves one measurement event (provider, candidates, chars,
//! ms, or omitted reason) in the launcher tick log.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use relay_config::proyecto::MapaCfg;
use serde::{Deserialize, Serialize};

use crate::lanzador::mapa;
use crate::lanzador::mapa::{correr, correr_rc, partir};

/// Post-compaction map (MAPA-COMPACTACION, MAPA-COMPACTACION-MCVIEW):
/// `[mapa] compactacion` may be one command or a list (each stdout its
/// own block, fail-open per command, one shared `max_chars`/`timeout_s`
/// total, `{principal}` = the changed file with the most changed
/// lines); the primitive lives with the launch map's spawn/wait
/// machinery; see [`crate::lanzador::mapa::tras_compactar`].
pub use crate::lanzador::mapa::tras_compactar;
/// Reads without an edit that fire the query when `[mapa] racha` is
/// absent or zero.
pub const RACHA_POR_DEFECTO: u64 = 6;

/// One dev session's read streak: how many reads since the last edit,
/// the distinct objectives seen in the streak (the query text), and
/// whether the query already answered in this streak.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Racha {
    pub lecturas: u64,
    #[serde(default)]
    pub objetivos: Vec<String>,
    #[serde(default)]
    pub citado: bool,
}

/// The streak length that fires `consulta` for this config.
#[must_use]
pub fn umbral(cfg: Option<&MapaCfg>) -> u64 {
    cfg.and_then(|c| (c.racha > 0).then_some(c.racha))
        .unwrap_or(RACHA_POR_DEFECTO)
}

/// Advance the streak with one tool call. An edit (`edit`/`write`)
/// resets the count; a read increments it, records its objective once,
/// and fires exactly when the count reaches `umbral` — the returned
/// flag is true only for that one call of the streak.
#[must_use]
pub fn siguiente(estado: &Racha, herramienta: &str, objetivo: &str, umbral: u64) -> (Racha, bool) {
    if herramienta == "edit" || herramienta == "write" {
        return (Racha::default(), false);
    }
    let mut nuevo = estado.clone();
    nuevo.lecturas = nuevo.lecturas.saturating_add(1);
    let objetivo = objetivo.trim();
    if !objetivo.is_empty() && !nuevo.objetivos.iter().any(|o| o == objetivo) {
        nuevo.objetivos.push(objetivo.to_string());
    }
    let dispara = nuevo.lecturas >= umbral.max(1) && !nuevo.citado;
    if dispara {
        nuevo.citado = true;
    }
    (nuevo, dispara)
}

/// Run `[mapa] consulta` for `q` in `worktree`, cut to `max_chars`:
/// the trimmed output, or `None` (fail-open: nothing to inject).
#[must_use]
pub fn consultar(cfg: Option<&MapaCfg>, q: &str, worktree: &str) -> Option<String> {
    let cfg = cfg?;
    let plantilla = cfg.consulta.as_deref().filter(|s| !s.trim().is_empty())?;
    let mut partes = mapa::partir(plantilla).into_iter();
    let programa = partes.next().filter(|p| !p.is_empty())?;
    let args: Vec<String> = partes
        .map(|p| p.replace("{q}", q).replace("{worktree}", worktree))
        .collect();
    let tope = Duration::from_secs(cfg.timeout_s.max(1));
    let salida = mapa::correr(&programa, &args, worktree, tope).ok()?;
    let max = usize::try_from(cfg.max_chars).unwrap_or(usize::MAX);
    let recorte: String = salida.chars().take(max).collect();
    if recorte.trim().is_empty() {
        return None;
    }
    Some(recorte)
}

/// File name for one session's streak: the id restricted to filename
/// characters plus a short hash, so odd ids cannot escape the directory
/// or collide after sanitizing.
fn nombre_sesion(sesion: &str) -> String {
    let limpio: String = sesion
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    let limpio = if limpio.is_empty() || limpio == "." || limpio == ".." {
        "sesion".to_string()
    } else {
        limpio
    };
    let mut hash: u32 = 2_166_136_261;
    for b in sesion.bytes() {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(16_777_619);
    }
    format!("{limpio}-{hash:08x}.json")
}

/// Path of one session's streak file inside the state directory.
#[must_use]
pub fn ruta_estado(dir: &Path, sesion: &str) -> PathBuf {
    dir.join(nombre_sesion(sesion))
}

/// The stored streak for `sesion`; a missing or unreadable file is a
/// fresh streak (fail-open: the count restarts, never blocks).
#[must_use]
pub fn leer_estado(dir: &Path, sesion: &str) -> Racha {
    std::fs::read_to_string(ruta_estado(dir, sesion))
        .ok()
        .and_then(|texto| serde_json::from_str(&texto).ok())
        .unwrap_or_default()
}

/// Persist `estado` for `sesion`, creating the state directory.
/// `false` when the write fails (the injection still happens; only
/// the memory of the streak is lost).
pub fn guardar_estado(dir: &Path, sesion: &str, estado: &Racha) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let Ok(texto) = serde_json::to_string(estado) else {
        return false;
    };
    std::fs::write(ruta_estado(dir, sesion), texto).is_ok()
}

/// One injection event line (`eventos.jsonl` in the state directory):
/// session, streak length, chars injected and wall time in ms — the
/// rows the MAPA-EXPLORACION measurement compares against the baseline.
pub fn registrar_evento(dir: &Path, sesion: &str, lecturas: u64, chars: usize, ms: u128) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let linea = serde_json::json!({
        "evento": "mapa-inyectado",
        "sesion": sesion,
        "racha": lecturas,
        "chars": chars,
        "ms": ms,
    });
    let _ = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(dir.join("eventos.jsonl"))
        .and_then(|mut f| {
            use std::io::Write as _;
            writeln!(f, "{linea}")
        });
}

/// What one duplicate-warning run measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resultado {
    /// Program the `duplicados` template names (`"-"` without config).
    pub proveedor: String,
    /// Candidate lines kept (`0` when omitted).
    pub candidatos: usize,
    /// Output chars kept (`0` when omitted).
    pub chars: usize,
    /// Why the warning was omitted (`None` when the section is written).
    pub motivo: Option<&'static str>,
    /// Wall time of the whole attempt, in milliseconds.
    pub ms: u128,
    /// Provider output kept for the report section (`None` when omitted).
    pub cuerpo: Option<String>,
}

/// Program plus argv with `{worktree}` and `{base}` replaced by whole
/// values; `None` without a program or without a `duplicados` command.
#[must_use]
pub fn argv_duplicados(comando: &str, worktree: &str, base: &str) -> Option<(String, Vec<String>)> {
    let mut partes = partir(comando).into_iter();
    let programa = partes.next().filter(|p| !p.is_empty())?;
    let args = partes
        .map(|p| p.replace("{worktree}", worktree).replace("{base}", base))
        .collect();
    Some((programa, args))
}

/// Run `[mapa] duplicados` once over the delivery diff. Never waits past
/// `timeout_s`; the returned measurement always describes the attempt.
#[must_use]
pub fn duplicados(cfg: Option<&MapaCfg>, worktree: &str, base: &str) -> Resultado {
    let inicio = Instant::now();
    let fin = |proveedor: &str,
               candidatos: usize,
               chars: usize,
               motivo: Option<&'static str>,
               cuerpo: Option<String>|
     -> Resultado {
        Resultado {
            proveedor: proveedor.to_string(),
            candidatos,
            chars,
            motivo,
            ms: inicio.elapsed().as_millis(),
            cuerpo,
        }
    };
    let Some(cfg) = cfg else {
        return fin("-", 0, 0, Some("sin-config"), None);
    };
    let Some(comando) = cfg.duplicados.as_deref().filter(|s| !s.trim().is_empty()) else {
        return fin("-", 0, 0, Some("sin-config"), None);
    };
    let Some((programa, args)) = argv_duplicados(comando, worktree, base) else {
        return fin("-", 0, 0, Some("vacio"), None);
    };
    let tope = Duration::from_secs(cfg.timeout_s.max(1));
    let max = usize::try_from(cfg.max_chars).unwrap_or(usize::MAX);
    match correr(&programa, &args, worktree, tope) {
        Ok(salida) => {
            let recorte: String = salida.chars().take(max).collect();
            let recorte = recorte.trim().to_string();
            if recorte.is_empty() {
                return fin(&programa, 0, 0, Some("vacio"), None);
            }
            let candidatos = recorte.lines().filter(|l| !l.trim().is_empty()).count();
            let chars = recorte.chars().count();
            fin(&programa, candidatos, chars, None, Some(recorte))
        }
        Err(motivo) => fin(&programa, 0, 0, Some(motivo), None),
    }
}

/// One line per run in the tick log: provider, candidates, chars and
/// time (or why the warning was omitted). Single line: the provider is
/// restricted to filename characters, like the launch map's event.
pub fn registrar(root: &Path, resultado: &Resultado) {
    let proveedor: String = resultado
        .proveedor
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
    let linea = match resultado.motivo {
        None => format!(
            "mapa-duplicados proveedor={proveedor} candidatos={} chars={} ms={}",
            resultado.candidatos, resultado.chars, resultado.ms
        ),
        Some(motivo) => format!(
            "mapa-duplicados omitido proveedor={proveedor} motivo={motivo} ms={}",
            resultado.ms
        ),
    };
    crate::consumidor::linea(
        &crate::lanzador::tick::qdir(root).join(crate::lanzador::tick::TICK_LOG),
        &linea,
    );
}

/// Heading of the duplicate section [`en_el_reporte`] writes.
pub const SECCION_DUPLICADOS: &str = "## Posibles duplicados";

/// The report block for one run: the section with the provider lines, or
/// the single fail-open line naming the motive.
#[must_use]
pub fn bloque(resultado: &Resultado) -> String {
    match &resultado.cuerpo {
        Some(cuerpo) => format!("{SECCION_DUPLICADOS}\n\n{}\n", cuerpo.trim()),
        None => format!(
            "Duplicados no revisados: motivo={}\n",
            resultado.motivo.unwrap_or("fallo")
        ),
    }
}

/// `texto` with any previous duplicate block (section or fail-open line)
/// replaced by this run's, appended at the end. Re-delivering the same
/// commit therefore never stacks sections.
#[must_use]
pub fn en_el_reporte(texto: &str, resultado: &Resultado) -> String {
    let mut conservado: Vec<&str> = Vec::new();
    let mut dentro = false;
    for linea in texto.lines() {
        let recorte = linea.trim();
        if recorte == SECCION_DUPLICADOS {
            dentro = true;
            continue;
        }
        if dentro {
            if recorte.starts_with("## ") {
                dentro = false;
            } else {
                continue;
            }
        }
        if linea.starts_with("Duplicados no revisados:") {
            continue;
        }
        conservado.push(linea);
    }
    while conservado.last().is_some_and(|l| l.trim().is_empty()) {
        conservado.pop();
    }
    let base = conservado.join("\n");
    if base.is_empty() {
        bloque(resultado)
    } else {
        format!("{base}\n\n{}", bloque(resultado))
    }
}

/// The duplicate section `texto` carries (the one [`en_el_reporte`]
/// wrote), heading included, or `None` without a non-empty section.
fn seccion_de(texto: &str) -> Option<String> {
    let mut cuerpo: Vec<&str> = Vec::new();
    let mut dentro = false;
    for linea in texto.lines() {
        let recorte = linea.trim();
        if !dentro {
            if recorte == SECCION_DUPLICADOS {
                dentro = true;
            }
            continue;
        }
        if recorte.starts_with("## ") {
            break;
        }
        cuerpo.push(linea);
    }
    if !dentro {
        return None;
    }
    let cuerpo = cuerpo.join("\n").trim().to_string();
    if cuerpo.is_empty() {
        return None;
    }
    Some(format!("{SECCION_DUPLICADOS}\n\n{cuerpo}"))
}

/// The motive of the fail-open line [`bloque`] wrote, or `None` when
/// `texto` carries none.
fn motivo_sin_revisar(texto: &str) -> Option<String> {
    for linea in texto.lines() {
        let Some(resto) = linea.trim_start().strip_prefix("Duplicados no revisados:") else {
            continue;
        };
        if let Some((_, motivo)) = resto.split_once("motivo=") {
            if let Some(motivo) = motivo.split_whitespace().next().filter(|m| !m.is_empty()) {
                return Some(motivo.to_string());
            }
        }
        return Some("fallo".to_string());
    }
    None
}

/// The duplicate block to copy into a notice (MAPA-FIRMA-PO): the
/// section [`en_el_reporte`] left in the report, cut to `[mapa]`
/// `max_chars` (4000 when the config omits it), or one
/// `sin mapa de duplicados (motivo)` line when the report carries no
/// section — the motive of its fail-open line, `sin-config` without a
/// `duplicados` command, or `sin-seccion` otherwise. Never re-runs the
/// command and never names the tool: it only reads what the report
/// already says.
#[must_use]
pub fn bloque_del_reporte(texto: Option<&str>, cfg: Option<&MapaCfg>) -> String {
    let max = cfg
        .and_then(|c| (c.max_chars > 0).then_some(c.max_chars))
        .unwrap_or(4000);
    let max = usize::try_from(max).unwrap_or(usize::MAX);
    if let Some(texto) = texto {
        if let Some(seccion) = seccion_de(texto) {
            return seccion
                .chars()
                .take(max)
                .collect::<String>()
                .trim_end()
                .to_string();
        }
        if let Some(motivo) = motivo_sin_revisar(texto) {
            return format!("sin mapa de duplicados ({motivo})");
        }
    }
    let motivo = match cfg {
        Some(c)
            if c.duplicados
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()) =>
        {
            "sin-seccion"
        }
        _ => "sin-config",
    };
    format!("sin mapa de duplicados ({motivo})")
}

/// Seconds between two tick-driven `preparar` attempts for one
/// project (MAPA-PREPARAR §3): the tick stats every entry on each
/// pass, but the initialization command runs at most once an hour.
pub const PREPARAR_REINTENTO_S: u64 = 3600;

/// What one `[mapa] preparar` entry attempt measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultadoPreparar {
    /// The entry's `listo` path (`"-"` when the entry had none).
    pub listo: String,
    /// Program the command names (`"-"` without one).
    pub proveedor: String,
    /// Why the tool is still not ready (`None` when `listo` exists
    /// after the attempt): `falta: <programa>`, `timeout`, `rc N`.
    pub motivo: Option<String>,
    /// Wall time of the attempt, in milliseconds.
    pub ms: u128,
}

/// Last-attempt memory of one project: when the last run happened
/// and, per `listo`, why it is still missing (`None` = it was ready).
/// One file per project in the mapa state directory the CLI resolves;
/// `relay estado --rol tecnica` reads it back for its `Mapa:` lines.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct EstadoPreparar {
    #[serde(default)]
    ultimo: u64,
    #[serde(default)]
    entradas: std::collections::BTreeMap<String, Option<String>>,
}

fn huella(texto: &str) -> u32 {
    let mut hash: u32 = 2_166_136_261;
    for b in texto.bytes() {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(16_777_619);
    }
    hash
}

/// State and lock file names for one project: the canonical path
/// (falling back to the given one) hashed, so two checkouts of the
/// same project never share a row.
fn archivos_preparar(proyecto: &Path) -> (String, String) {
    let clave = std::fs::canonicalize(proyecto).unwrap_or_else(|_| proyecto.to_path_buf());
    let h = huella(&clave.to_string_lossy());
    (
        format!("mapa-preparar-{h:08x}.json"),
        format!("mapa-preparar-{h:08x}.lock"),
    )
}

fn leer_estado_preparar(dir: &Path, proyecto: &Path) -> EstadoPreparar {
    let (nombre, _) = archivos_preparar(proyecto);
    std::fs::read_to_string(dir.join(nombre))
        .ok()
        .and_then(|texto| serde_json::from_str(&texto).ok())
        .unwrap_or_default()
}

fn guardar_estado_preparar(dir: &Path, proyecto: &Path, estado: &EstadoPreparar) -> bool {
    let (nombre, _) = archivos_preparar(proyecto);
    let Ok(texto) = serde_json::to_string(estado) else {
        return false;
    };
    std::fs::write(dir.join(nombre), texto).is_ok()
}

/// Program (first token) of a command template, `""` when empty.
fn programa_de(comando: &str) -> String {
    partir(comando).into_iter().next().unwrap_or_default()
}

/// Entries that can act: both `listo` and `comando` non-blank.
fn entradas_activas(cfg: &MapaCfg) -> Vec<&relay_config::proyecto::PrepararCfg> {
    cfg.preparar
        .iter()
        .filter(|e| !e.listo.trim().is_empty() && !e.comando.trim().is_empty())
        .collect()
}

/// One measurement line per attempted entry in `preparar.log` of the
/// state directory (the tick-log pattern of [`registrar`], for the
/// runs no inbox owns). Single line: whitespace in fields becomes `_`.
pub fn registrar_preparar(dir: &Path, resultado: &ResultadoPreparar) {
    let limpio = |s: &str| -> String {
        s.chars()
            .map(|c| if c.is_whitespace() { '_' } else { c })
            .collect()
    };
    let linea = match &resultado.motivo {
        None => format!(
            "mapa-preparar listo={} proveedor={} ms={}",
            limpio(&resultado.listo),
            limpio(&resultado.proveedor),
            resultado.ms
        ),
        Some(motivo) => format!(
            "mapa-preparar omitido listo={} proveedor={} motivo={} ms={}",
            limpio(&resultado.listo),
            limpio(&resultado.proveedor),
            limpio(motivo),
            resultado.ms
        ),
    };
    let _ = std::fs::create_dir_all(dir);
    crate::consumidor::linea(&dir.join("preparar.log"), &linea);
}

fn correr_preparar(
    cfg: Option<&MapaCfg>,
    proyecto: &Path,
    dir: &Path,
    ahora: u64,
    forzar: bool,
) -> Vec<ResultadoPreparar> {
    let Some(cfg) = cfg else {
        return Vec::new();
    };
    let entradas = entradas_activas(cfg);
    if entradas.is_empty() {
        return Vec::new();
    }
    let faltan: Vec<_> = entradas
        .iter()
        .filter(|e| !proyecto.join(&e.listo).exists())
        .collect();
    if faltan.is_empty() {
        return Vec::new();
    }
    let _ = std::fs::create_dir_all(dir);
    // Candado por proyecto: non-blocking flock; a rival preparar for
    // the same project already runs the same commands, so skip.
    let (_, candado) = archivos_preparar(proyecto);
    let guardia = match std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(&candado))
    {
        Ok(f) => match f.try_lock() {
            Ok(()) => Some(f),
            Err(_) => return Vec::new(),
        },
        Err(_) => None,
    };
    let _guardia = guardia;
    let mut estado = leer_estado_preparar(dir, proyecto);
    if !forzar
        && estado.ultimo > 0
        && ahora >= estado.ultimo
        && ahora - estado.ultimo < PREPARAR_REINTENTO_S
    {
        return Vec::new();
    }
    let tope = Duration::from_secs(cfg.timeout_s.max(1));
    let dir_txt = proyecto.to_string_lossy().into_owned();
    let mut resultados = Vec::new();
    for entrada in faltan {
        let inicio = Instant::now();
        let partes = partir(&entrada.comando);
        let (programa, args) = partes.split_first().map_or_else(
            || (String::new(), Vec::new()),
            |(p, resto)| (p.clone(), resto.to_vec()),
        );
        let motivo = if programa.is_empty() {
            Some("vacio".to_string())
        } else {
            match correr_rc(&programa, &args, &dir_txt, tope) {
                Err("sin-programa") => Some(format!("falta: {programa}")),
                Err("timeout") => Some("timeout".to_string()),
                Err(_) => Some("fallo".to_string()),
                Ok(0) if proyecto.join(&entrada.listo).exists() => None,
                Ok(0) => Some("sin-listo".to_string()),
                Ok(rc) => Some(format!("rc {rc}")),
            }
        };
        let resultado = ResultadoPreparar {
            listo: entrada.listo.clone(),
            proveedor: if programa.is_empty() {
                "-".to_string()
            } else {
                programa
            },
            motivo,
            ms: inicio.elapsed().as_millis(),
        };
        registrar_preparar(dir, &resultado);
        estado
            .entradas
            .insert(resultado.listo.clone(), resultado.motivo.clone());
        resultados.push(resultado);
    }
    if !resultados.is_empty() {
        estado.ultimo = ahora;
        guardar_estado_preparar(dir, proyecto, &estado);
    }
    resultados
}

/// `relay mapa preparar` core (MAPA-PREPARAR §2): run each entry's
/// command in the project while its `listo` is missing, under the
/// per-project lock and `timeout_s`, one measurement line per entry.
/// Always returns (never errors); the CLI exits 0 either way.
#[must_use]
pub fn preparar(cfg: Option<&MapaCfg>, proyecto: &Path, dir: &Path) -> Vec<ResultadoPreparar> {
    let ahora = relay_core::entorno::epoch_now() as u64;
    correr_preparar(cfg, proyecto, dir, ahora, true)
}

/// Tick-driven twin (§3): same, but at most once per
/// [`PREPARAR_REINTENTO_S`] per project — the tick stats the entries
/// on every pass and only a missing one after the hour runs.
#[must_use]
pub fn preparar_si_toca(
    cfg: Option<&MapaCfg>,
    proyecto: &Path,
    dir: &Path,
    ahora: u64,
) -> Vec<ResultadoPreparar> {
    correr_preparar(cfg, proyecto, dir, ahora, false)
}

/// `relay estado --rol tecnica` lines (§4): one
/// `Mapa: <listo> falta (<motivo>)` per entry still missing on disk
/// after its last attempt, with that attempt's motive. Ready, or
/// never attempted, entries print nothing.
#[must_use]
pub fn lineas_falta(cfg: Option<&MapaCfg>, proyecto: &Path, dir: &Path) -> Vec<String> {
    let Some(cfg) = cfg else {
        return Vec::new();
    };
    let estado = leer_estado_preparar(dir, proyecto);
    let mut lineas = Vec::new();
    for entrada in entradas_activas(cfg) {
        if proyecto.join(&entrada.listo).exists() {
            continue;
        }
        let Some(motivo) = estado.entradas.get(&entrada.listo) else {
            continue;
        };
        let motivo = motivo.clone().unwrap_or_else(|| {
            let programa = programa_de(&entrada.comando);
            if programa.is_empty() {
                "sin-listo".to_string()
            } else {
                format!("falta: {programa}")
            }
        });
        lineas.push(format!("Mapa: {} falta ({motivo})", entrada.listo));
    }
    lineas
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn resultado(cuerpo: Option<&str>, motivo: Option<&'static str>) -> Resultado {
        Resultado {
            proveedor: "doble".to_string(),
            candidatos: cuerpo.map_or(0, |c| c.lines().count()),
            chars: cuerpo.map_or(0, str::len),
            motivo,
            ms: 1,
            cuerpo: cuerpo.map(str::to_string),
        }
    }

    #[test]
    fn el_reporte_reemplaza_el_bloque_sin_apilarlo() {
        let texto = "# R\n\n## Decisiones fuera del ticket\n\nNinguna.\n";
        let ok = resultado(Some("nuevo a -> b.rs:1"), None);
        let una = en_el_reporte(texto, &ok);
        let dos = en_el_reporte(&una, &ok);
        assert_eq!(una, dos, "{una}");
        assert_eq!(una.matches("## Posibles duplicados").count(), 1, "{una}");
        let fallo = resultado(None, Some("fallo"));
        let tres = en_el_reporte(&dos, &fallo);
        assert!(!tres.contains("## Posibles duplicados"), "{tres}");
        assert!(
            tres.contains("Duplicados no revisados: motivo=fallo"),
            "{tres}"
        );
        assert_eq!(en_el_reporte(&tres, &fallo), tres, "{tres}");
    }
}
