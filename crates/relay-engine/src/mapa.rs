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

use std::path::{Path, PathBuf};
use std::time::Duration;

use relay_config::proyecto::MapaCfg;
use serde::{Deserialize, Serialize};

use crate::lanzador::mapa;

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
