//! AVISO-DISCO: low disk stops every launch, so the owner hears it.
//!
//! 2026-12-08: free disk sat under the floor for over 20 minutes with 0 devs
//! and only the launcher's tick log knew. The avisos pass measures the disk
//! of the gestion and, under the floor, sends one `[al-dueño]` per day.
//!
//! TMP-HUERFANOS: the notice also names the 5 biggest direct children among
//! the home, the worktree roots, the build caches and the temp roots, each
//! sized with a capped `du -sk` (`?` on timeout), so the owner sees where
//! the space went instead of `du`-ing the home by hand.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Default free-disk floor under which no dev is launched (GB).
pub const DISCO_MIN_GB: f64 = 20.0;

/// How many big dirs the low-disk notice names.
pub const TOP_DIRS: usize = 5;

/// One `du -sk` may take this long before its entry reports `?`.
pub const DU_TIMEOUT: Duration = Duration::from_secs(5);

/// Whole-pass budget for sizing the top dirs; entries past it report `?`.
pub const DU_BUDGET: Duration = Duration::from_secs(30);

/// Free-disk floor of this machine: `[topes] gate_disco_min_gb` of the
/// machine config, else [`DISCO_MIN_GB`]. The launcher and the daily notice
/// read this one value (owner 2026-12-15: 20 → 15 while the disk sits at
/// 17 GB and the rest of the usage is shared APFS clones).
#[must_use]
pub fn minimo() -> f64 {
    minimo_en(relay_core::entorno::agent_relay_dir().as_deref())
}

/// [`minimo`] with the machine dir injected (tests).
#[must_use]
pub fn minimo_en(dir: Option<&Path>) -> f64 {
    dir.and_then(|d| relay_config::tope_maquina_en(d, "gate_disco_min_gb"))
        .filter(|gb| *gb > 0.0)
        .unwrap_or(DISCO_MIN_GB)
}

/// Free GB on the volume of `ruta`; infinite when it cannot be read
/// (fail-open: an unreadable disk never blocks or alarms).
#[must_use]
pub fn libre_gb(ruta: &Path) -> f64 {
    nix::sys::statvfs::statvfs(ruta)
        .ok()
        .map_or(f64::INFINITY, |v| {
            v.blocks_available() as f64 * v.fragment_size() as f64 / 1_000_000_000.0
        })
}

/// Candidate dirs the notice sizes: the direct children of the user's home,
/// of each worktree root (`~/.scrum-worktrees/*`) and of the machine temp
/// roots, plus the engine's `extras` (its build-cache dirs). Deduped and
/// sorted; only entries that still exist, without symlinks or newlines
/// (a newline would corrupt the batched `du` parsing below).
#[must_use]
pub fn top_candidates(extras: &[PathBuf]) -> Vec<PathBuf> {
    top_candidates_en(
        relay_core::entorno::casa().as_deref(),
        &temp_roots(),
        extras,
    )
}

/// [`top_candidates`] with the machine dirs injected (tests).
#[must_use]
pub fn top_candidates_en(
    home: Option<&Path>,
    tmps: &[PathBuf],
    extras: &[PathBuf],
) -> Vec<PathBuf> {
    let mut seen: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |path: PathBuf| {
        if path.as_os_str().as_encoded_bytes().contains(&b'\n') {
            return;
        }
        if seen.insert(path.clone()) {
            out.push(path);
        }
    };
    if let Some(home) = home {
        for kid in children_of(home) {
            push(kid);
        }
        for root in worktree_roots(home) {
            for kid in children_of(&root) {
                push(kid);
            }
        }
    }
    for root in tmps {
        for kid in children_of(root) {
            push(kid);
        }
    }
    for extra in extras {
        if extra
            .symlink_metadata()
            .is_ok_and(|m| !m.file_type().is_symlink())
        {
            push(extra.clone());
        }
    }
    out.sort();
    out
}

/// Direct children of `dir` that still exist and are not symlinks.
fn children_of(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.symlink_metadata()
                .is_ok_and(|m| !m.file_type().is_symlink())
        })
        .collect()
}

/// Worktree roots of this machine: `~/.scrum-worktrees/*`, one per repo
/// whose managed worktrees live there.
fn worktree_roots(home: &Path) -> Vec<PathBuf> {
    let base = home.join(".scrum-worktrees");
    let Ok(entries) = std::fs::read_dir(&base) else {
        return Vec::new();
    };
    let mut roots: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.symlink_metadata()
                .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
        })
        .collect();
    roots.sort();
    roots
}

/// Machine temp roots, deduplicated by canonical path.
pub fn temp_roots() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in [
        std::env::temp_dir(),
        PathBuf::from("/tmp"),
        PathBuf::from("/private/tmp"),
    ] {
        let key = std::fs::canonicalize(&root).unwrap_or(root);
        if !out.contains(&key) {
            out.push(key);
        }
    }
    out
}

/// Paths per `du -sk` batch: one process sizes the whole chunk instead of
/// one process per entry, so a 20k-entry temp root costs hundreds of spawns
/// instead of tens of thousands.
const DU_CHUNK: usize = 64;

/// Kilobytes per path of one `du -sk` chunk, in chunk order; a missing or
/// unparsable line reads as `None`. The whole chunk times out together:
/// every entry in it reports `?`.
fn du_chunk(paths: &[PathBuf], timeout: Duration) -> Vec<Option<u64>> {
    use std::io::Read as _;
    let missing = vec![None; paths.len()];
    let mut child = std::process::Command::new("du")
        .arg("-sk")
        .args(paths)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok();
    let Some(ref mut child) = child else {
        return missing;
    };
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut text = String::new();
                if let Some(mut out) = child.stdout.take() {
                    let _ = out.read_to_string(&mut text);
                }
                if !status.success() {
                    return missing;
                }
                let mut sizes: std::collections::HashMap<String, u64> =
                    std::collections::HashMap::new();
                for line in text.lines() {
                    if let Some((size, path)) = line.split_once('\t') {
                        if let Ok(kb) = size.trim().parse::<u64>() {
                            sizes.insert(path.trim().to_string(), kb);
                        }
                    }
                }
                return paths
                    .iter()
                    .map(|p| sizes.get(&p.to_string_lossy().into_owned()).copied())
                    .collect();
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return missing;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return missing;
            }
        }
    }
}

/// The biggest of `paths`, sized now within [`DU_BUDGET`]; unknown sizes
/// sort last. At most [`TOP_DIRS`] entries. Chunks past the budget are
/// skipped, never listed: the notice names what was measured.
#[must_use]
pub fn measure_top(paths: &[PathBuf]) -> Vec<(PathBuf, Option<u64>)> {
    let budget = Instant::now() + DU_BUDGET;
    let mut out = Vec::new();
    for chunk in paths.chunks(DU_CHUNK) {
        if Instant::now() >= budget {
            break;
        }
        for (path, kb) in chunk.iter().zip(du_chunk(chunk, DU_TIMEOUT)) {
            out.push((path.clone(), kb));
        }
    }
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out.truncate(TOP_DIRS);
    out
}

/// Shortest rendering of a `du -sk` size: `12.3 GB`, `800.0 MB`, `512 KB`.
fn format_kb(kb: u64) -> String {
    let bytes = kb as f64 * 1024.0;
    if bytes >= 1_000_000_000.0 {
        format!("{:.1} GB", bytes / 1_000_000_000.0)
    } else if bytes >= 1_000_000.0 {
        format!("{:.1} MB", bytes / 1_000_000.0)
    } else {
        format!("{kb} KB")
    }
}

/// `(texto, clave)` of the daily notice, with the top dirs injected
/// (tests): `medidas` are `(path, du kilobytes)` with `None` for entries
/// whose `du` timed out. `dia` (YYYY-MM-DD) keys it so the pass sends it
/// once per day.
#[must_use]
pub fn aviso_con(
    libre: f64,
    minimo: f64,
    dia: &str,
    medidas: &[(PathBuf, Option<u64>)],
) -> Option<(String, String)> {
    if libre >= minimo {
        return None;
    }
    let mut texto = format!(
        "[al-dueño] disco bajo: {libre:.1} GB libres < {minimo:.0} GB, el lanzador no arranca \
         devs. Libera espacio (target/ de worktrees cerrados, cachés de build) para reanudar."
    );
    if !medidas.is_empty() {
        // The pass hands over the top entries in order; the cap holds here
        // too, so no caller can stretch the notice past five dirs.
        let top: Vec<String> = medidas
            .iter()
            .take(TOP_DIRS)
            .map(|(path, kb)| {
                let size = kb.map_or_else(|| "?".to_string(), format_kb);
                format!("{}: {size}", path.display())
            })
            .collect();
        texto.push_str(&format!(
            " Mayores (du cuenta clones APFS completos): {}.",
            top.join(", ")
        ));
    }
    Some((texto, format!("disco-bajo:{dia}")))
}

/// Whether today's low-disk notice already went out from `raiz`: the
/// reserved send key persists, so the pass skips the (capped but non-free)
/// measuring and sends nothing twice. Missing or unreadable base reads as
/// not sent: the send path still dedups by key.
#[must_use]
pub fn ya_avisado(raiz: &Path, dia: &str) -> bool {
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(raiz)) else {
        return false;
    };
    relay_log::buzon::clave_contiene(&base, &format!("disco-bajo:{dia}")).unwrap_or(false)
}

/// `(texto, clave)` of the daily notice over exactly `paths`, sized now.
/// The pass calls this with the full candidates; tests call it with fake
/// dirs so they never scan the machine.
#[must_use]
pub fn aviso_medido(
    libre: f64,
    minimo: f64,
    dia: &str,
    paths: &[PathBuf],
) -> Option<(String, String)> {
    if libre >= minimo {
        return None;
    }
    let medidas = measure_top(paths);
    aviso_con(libre, minimo, dia, &medidas)
}
/// `(texto, clave)` of the daily notice when `libre` is under `minimo`,
/// naming the biggest dirs among the home, the worktree roots, the
/// engine's `extras` build caches and the temp roots; `dia` (YYYY-MM-DD)
/// keys it so the pass sends it once per day. Measures only when the
/// notice fires, with a capped `du` per entry.
#[must_use]
pub fn aviso(libre: f64, minimo: f64, dia: &str, extras: &[PathBuf]) -> Option<(String, String)> {
    if libre >= minimo {
        return None;
    }
    let medidas = measure_top(&top_candidates(extras));
    aviso_con(libre, minimo, dia, &medidas)
}
