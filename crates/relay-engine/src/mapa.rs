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
//! gains no new check and the PM decides.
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
use crate::lanzador::mapa::{correr, partir};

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

/// The report block for one run: the section with the provider lines, or
/// the single fail-open line naming the motive.
#[must_use]
pub fn bloque(resultado: &Resultado) -> String {
    match &resultado.cuerpo {
        Some(cuerpo) => format!("## Posibles duplicados\n\n{}\n", cuerpo.trim()),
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
        if recorte == "## Posibles duplicados" {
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
