//! Request-owned resources freed on state transitions (RESOURCES-LIFECYCLE).
//!
//! The core never names a language: which build output belongs to a request
//! comes from `[resources] build_dirs` in proyecto.toml; everything else
//! (worktree, branch, processes, temp dirs) is language-agnostic.
//!
//! Effects run on the transition; the event stays the only truth, no
//! command to remember. Every effect fails closed: a live session keeps the
//! worktree and writes the reason. An unpushed, unintegrated commit keeps
//! only the branch, which holds the commits; the worktree goes, since a
//! terminal request has nobody left to work in it.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use relay_git::arbol::Git;
use serde_json::{json, Value};

/// Why a terminal request's branch outlives its worktree.
pub const BRANCH_KEPT: &str = "branch kept: unpushed, unintegrated commit";

/// Is `status` final, in either spelling? (`descartado` and the legacy
/// `dropped` normalize to `discarded`; see `relay_log::consultas`.) One
/// place, so a receipt written `discarded` by the single writer prunes
/// exactly like one written `descartado` by an older path.
#[must_use]
pub fn is_terminal(status: &str) -> bool {
    relay_log::consultas::es_final(status)
}

/// What a transition frees for one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The dev's processes are gone; the worktree stays.
    FreeProcesses,
    /// The declared build output is gone; tracked files stay.
    FreeBuildDirs,
    /// Worktree, branch, temp dirs and processes are gone.
    FreeAll,
    /// Worktree, temp dirs and processes are gone; the branch stays because
    /// it carries unpushed, unintegrated commits.
    FreeWorktree,
    /// Nothing is removed; the receipt carries the reason.
    Keep(String),
}

/// The effect of one transition over liveness evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transition {
    /// `delivered` once the session is idle.
    Delivered,
    /// A PR was registered for the head.
    PrRegistered,
    /// `integrated`, `superseded`, `descartado` or `closed`.
    Terminal,
}

/// Pure decision: what `transition` frees given the evidence.
///
/// A live session always keeps; an unpushed, unintegrated commit keeps the
/// branch of a terminal request, never its worktree. The worktree stays on
/// `delivered` by design.
#[must_use]
pub fn plan(transition: Transition, session_alive: bool, unpushed_unintegrated: bool) -> Outcome {
    match transition {
        Transition::Delivered if session_alive => {
            Outcome::Keep("live session in the worktree".to_string())
        }
        Transition::Delivered => Outcome::FreeProcesses,
        Transition::PrRegistered => Outcome::FreeBuildDirs,
        Transition::Terminal if session_alive => {
            Outcome::Keep("live session in the worktree".to_string())
        }
        Transition::Terminal if unpushed_unintegrated => Outcome::FreeWorktree,
        Transition::Terminal => Outcome::FreeAll,
    }
}

/// Declared build output of the project, or nothing without `[resources]`
/// (criterion 6: only worktree/branch/processes are handled then).
#[must_use]
pub fn build_dirs(config: &relay_config::ProyectoConfig) -> Vec<String> {
    config
        .resources
        .as_ref()
        .map(|r| r.build_dirs.clone())
        .unwrap_or_default()
}

/// Temp dir of one dev: `<worktree>/<first build dir>/relay-tmp`, created.
/// What the dev leaves in its `TMPDIR` (a second target, logs, clones) is
/// then build output of its own worktree, freed with it on delivery, PR or
/// discard; under the shared temp dir it outlived every request (2026-12-17:
/// 9 GB). `None` without a declared build dir or when it cannot be created.
#[must_use]
pub fn dev_tmpdir(config: &relay_config::ProyectoConfig, worktree: &Path) -> Option<PathBuf> {
    let primero = build_dirs(config)
        .into_iter()
        .find(|d| is_relative_build_dir(d))?;
    let tmp = worktree.join(primero).join("relay-tmp");
    std::fs::create_dir_all(&tmp).ok()?;
    Some(tmp)
}

/// Whether `dir` names build output inside the worktree: relative, never
/// absolute, never escaping with `..`. The single rule for seeding
/// (`seed`) and freeing (`remove_build_dirs`) build dirs.
#[must_use]
pub fn is_relative_build_dir(dir: &str) -> bool {
    let rel = Path::new(dir);
    !rel.is_absolute()
        && !rel
            .components()
            .any(|c| c == std::path::Component::ParentDir)
}

/// Removes the declared build dirs inside `worktree`, returning the ones
/// actually freed. Absolute entries and `..` escapes are skipped: the
/// declaration may only name output inside the worktree. Tracked files are
/// never touched: when a listed directory holds tracked files (`git
/// ls-files -- <dir>` is non-empty) only its untracked and ignored content
/// goes (equivalent to `git clean -fdx -- <dir>`); without tracked files
/// the whole directory goes, as before. Outside a git repo the whole
/// directory goes, as before.
pub fn remove_build_dirs(worktree: &Path, dirs: &[String]) -> Vec<String> {
    let mut removed = Vec::new();
    for dir in dirs {
        if !is_relative_build_dir(dir) {
            continue;
        }
        let rel = Path::new(dir);
        let target = worktree.join(rel);
        if !target.is_dir() {
            continue;
        }
        match has_tracked_files(worktree, rel) {
            Some(true) => {
                if clean_untracked(worktree, rel) {
                    removed.push(dir.clone());
                }
            }
            _ => {
                if std::fs::remove_dir_all(&target).is_ok() {
                    removed.push(dir.clone());
                }
            }
        }
    }
    removed
}

/// Do `git ls-files -- <rel>` under `worktree` list tracked files? `None`
/// when git cannot answer (not a repo, git missing): the caller keeps the
/// current behaviour then.
fn has_tracked_files(worktree: &Path, rel: &Path) -> Option<bool> {
    let out = relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(worktree)
        .arg("ls-files")
        .arg("--")
        .arg(rel)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(!String::from_utf8_lossy(&out.stdout).trim().is_empty())
}

/// Removes only untracked and ignored content under `rel` (equivalent to
/// `git clean -fdx -- <rel>`), leaving tracked files intact.
fn clean_untracked(worktree: &Path, rel: &Path) -> bool {
    relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(worktree)
        .arg("clean")
        .arg("-fdx")
        .arg("--")
        .arg(rel)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Bytes under `dir` and the newest mtime in it (epoch seconds), ignoring
/// errors and never following symlinks (a linked `target` pointing outside
/// the worktree must never count outside bytes, nor be removed below). The
/// mtime is the LRU clock of the build-cache trim: the last time anything
/// in the tree was written.
fn dir_stats(dir: &Path) -> (u64, f64) {
    let mut total = 0u64;
    let mut newest = std::fs::metadata(dir)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs_f64());
    let Ok(rd) = std::fs::read_dir(dir) else {
        return (0, newest);
    };
    for entry in rd.flatten() {
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if let Ok(t) = meta.modified().and_then(|t| {
            t.duration_since(std::time::UNIX_EPOCH)
                .map_err(std::io::Error::other)
        }) {
            newest = newest.max(t.as_secs_f64());
        }
        if meta.file_type().is_symlink() {
            continue;
        } else if meta.is_dir() {
            let (bytes, inner) = dir_stats(&entry.path());
            total = total.saturating_add(bytes);
            newest = newest.max(inner);
        } else {
            total = total.saturating_add(meta.len());
        }
    }
    (total, newest)
}

/// Bytes under `dir`, ignoring errors and never following symlinks.
fn dir_bytes(dir: &Path) -> u64 {
    dir_stats(dir).0
}

/// Frees `<worktree>/target` (DESCARTE-LIBERA-TARGET) and reports the bytes
/// gone, best-effort: a missing `target`, a file or symlink in its place,
/// or any IO error frees nothing and reports zero, never failing the
/// caller. Only `target` directly under the worktree goes; anything else —
/// tracked code included — stays.
#[must_use]
pub fn liberar_target(worktree: &Path) -> u64 {
    let target = worktree.join("target");
    let Ok(meta) = std::fs::symlink_metadata(&target) else {
        return 0;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return 0;
    }
    let bytes = dir_bytes(&target);
    if std::fs::remove_dir_all(&target).is_ok() {
        bytes
    } else {
        0
    }
}

/// Temp dirs of one request: entries under `tmp` carrying the request id
/// in the name.
#[must_use]
pub fn temp_dirs_in(tmp: &Path, id: &str) -> Vec<PathBuf> {
    std::fs::read_dir(tmp)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .is_some_and(|n| n.to_string_lossy().contains(id))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Removes the temp dirs of one request under `tmp`, returning the removed.
pub fn remove_temp_dirs_in(tmp: &Path, id: &str) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    for dir in temp_dirs_in(tmp, id) {
        if std::fs::remove_dir_all(&dir).is_ok() {
            removed.push(dir);
        }
    }
    removed
}

/// Removes the temp dirs of one request, returning the ones removed.
pub fn remove_temp_dirs(id: &str) -> Vec<PathBuf> {
    let tmp = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".to_string());
    remove_temp_dirs_in(Path::new(&tmp), id)
}

/// The harness could not be asked whether the session runs: the worktree
/// is kept fail-closed and this is the recorded reason.
pub const HARNESS_NO_CONSULTABLE: &str = "harness no consultable";

/// The harness runs this session right now: the worktree is kept and this
/// is the recorded reason.
pub const SESION_EN_CURSO: &str = "live session in the worktree";

/// The production port for retiring `root`'s worktree: the agents' reports
/// and this machine's session store behind the launcher's `Puerto`
/// vocabulary. Production callers pass it to the effects below; tests pass
/// their own port.
pub fn puerto_real(root: &Path) -> crate::lanzador::encolar::PuertoHarness {
    crate::lanzador::encolar::PuertoHarness::new(root, relay_harness::fabrica::tienda())
}

fn pid_vivo_real(pid: i32) -> bool {
    relay_core::proceso::viva(pid)
}

/// Does the branch hold commits neither pushed nor integrated? The tip past
/// `base` and outside `origin/main` means unpushed work; a missing branch
/// holds nothing to protect. Any other git failure reads as unpushed
/// (fail closed).
#[must_use]
pub fn unpushed_unintegrated(git: &dyn Git, project: &Path, branch: &str, base: &str) -> bool {
    let tip = match git.correr(project, &["rev-parse", &format!("refs/heads/{branch}")]) {
        Ok(t) => t.trim().to_string(),
        Err(_) => return false,
    };
    if tip == base {
        return false;
    }
    match relay_git::ancestro(git, project, &tip, "origin/main") {
        Ok(true) => false,
        Ok(false) => true,
        Err(_) => true,
    }
}

/// Whether the branch (in `project`) or the worktree HEAD (in `dir`) has a
/// commit newer than `ventana_s` (VIGIA-SIN-FALSO-CAIDO): a dev that
/// committed that recently is working, even when its harness session reads
/// dead. An unknown revision is no evidence (try the next candidate); an
/// answered-but-unreadable repo reads as recent (fail open: a broken probe
/// never buries a live dev, like `unpushed_unintegrated`).
#[must_use]
pub fn recent_commit(
    git: &dyn Git,
    project: &Path,
    branch: &str,
    dir: &Path,
    ventana_s: f64,
    ahora: f64,
) -> bool {
    let mut candidatos: Vec<(&Path, &str)> = Vec::new();
    if !project.as_os_str().is_empty() && !branch.is_empty() {
        candidatos.push((project, branch));
    }
    if dir.is_dir() {
        candidatos.push((dir, "HEAD"));
    }
    for (repo, rev) in candidatos {
        if git.correr(repo, &["rev-parse", "--verify", rev]).is_err() {
            continue;
        }
        match git.correr(repo, &["log", "-1", "--format=%ct", rev]) {
            Ok(salida) => match salida.trim().parse::<f64>() {
                Ok(ts) => {
                    if ahora - ts <= ventana_s {
                        return true;
                    }
                }
                Err(_) => return true,
            },
            Err(_) => return true,
        }
    }
    false
}

/// Whether any live process outside this process's own chain and the
/// watched dev's tree runs a real `entregar` for `id`
/// (VIGIA-SIN-FALSO-CAIDO, VIGIA-ESPERA-ENTREGA): the dev's delivery is in
/// flight, even when its harness session reads dead. Best-effort snapshot
/// scan, like the target-dir guard below: a missed process only fails to
/// add this protection, it never sweeps anything by itself.
#[must_use]
pub fn delivery_in_flight(id: &str, vigilado: u32) -> bool {
    if id.is_empty() {
        return false;
    }
    let Some(tabla) = relay_core::proceso::listar() else {
        return false;
    };
    entrega_en_curso(&tabla, id, vigilado, std::process::id())
}

/// Pure over one process snapshot: a real `entregar` of `id` runs in it,
/// outside `vigilado`'s tree and `propio`'s ancestor chain. The watched
/// dev's tree is dropped because its own argv quotes the delivery command
/// (the prompt), so no process of a turn can hold itself in flight.
#[must_use]
pub fn entrega_en_curso(
    tabla: &[relay_core::proceso::ProcesoInfo],
    id: &str,
    vigilado: u32,
    propio: u32,
) -> bool {
    if id.is_empty() {
        return false;
    }
    let mut fuera = relay_core::proceso::ancestros(tabla, propio);
    fuera.extend(arbol(tabla, vigilado));
    tabla
        .iter()
        .any(|p| !fuera.contains(&p.pid) && es_entrega_de(p, id))
}

/// `raiz` and every process below it in `tabla` (a ppid walk). Empty for 0:
/// an absent pid is no tree, never the whole table.
fn arbol(tabla: &[relay_core::proceso::ProcesoInfo], raiz: u32) -> Vec<u32> {
    if raiz == 0 {
        return Vec::new();
    }
    let mut vistos = vec![raiz];
    let mut i = 0;
    while i < vistos.len() {
        let padre = vistos[i];
        i += 1;
        for p in tabla {
            if p.ppid == padre && !vistos.contains(&p.pid) {
                vistos.push(p.pid);
            }
        }
    }
    vistos
}

/// Whether a live process of the dev's turn runs under the watched CLI's
/// worktree (VIGIA-SEGUNDO-PLANO): the dev's own background work holds the
/// watcher's silence. `desde` is the epoch second the watcher started, so
/// the harness's own long-lived helpers (MCP servers born with the session)
/// do not hold it forever. Best-effort snapshot scan, like
/// `delivery_in_flight`: a missed process only fails to add this
/// protection, it never cuts by itself. "Trabajo vivo" is the same rule
/// here as for the finished CLI ([`trabajo_suelto_con`]): the caller's
/// declared auxiliaries never count, per process — their own children
/// (a build inside one of their terminals) still do.
#[must_use]
pub fn trabajo_in_flight(
    vigilado: u32,
    desde: u64,
    es_auxiliar: &dyn Fn(&relay_core::proceso::ProcesoInfo) -> bool,
) -> bool {
    let Some(tabla) = relay_core::proceso::listar() else {
        return false;
    };
    trabajo_en_curso(&tabla, vigilado, std::process::id(), desde, es_auxiliar)
}

/// Pure over one process snapshot: a live process outside `vigilado`'s tree
/// and `propio`'s ancestor chain has its cwd under the watched CLI's cwd (the
/// launcher starts the dev in its worktree) and was born after `desde`. The
/// watched tree is dropped for the same reason as in `entrega_en_curso`: its
/// argv quotes the turn's own prompt. A row without cwd (a platform that
/// hides it) never matches.
#[must_use]
pub fn trabajo_en_curso(
    tabla: &[relay_core::proceso::ProcesoInfo],
    vigilado: u32,
    propio: u32,
    desde: u64,
    es_auxiliar: &dyn Fn(&relay_core::proceso::ProcesoInfo) -> bool,
) -> bool {
    let Some(top) = tabla
        .iter()
        .find(|p| p.pid == vigilado)
        .map(|p| &p.cwd)
        .filter(|c| !c.as_os_str().is_empty())
    else {
        return false;
    };
    let top = relay_core::fs::canonical(top).unwrap_or_else(|_| top.clone());
    let mut fuera = relay_core::proceso::ancestros(tabla, propio);
    fuera.extend(arbol(tabla, vigilado));
    tabla
        .iter()
        .any(|p| es_trabajo(p, &top, &fuera, desde) && !es_auxiliar(p))
}

/// One row of the dev's own work: live, not excluded, born after `desde`,
/// running under `bajo`.
fn es_trabajo(
    p: &relay_core::proceso::ProcesoInfo,
    bajo: &Path,
    excluir: &[u32],
    desde: u64,
) -> bool {
    !p.zombie && !excluir.contains(&p.pid) && p.start_time > desde && p.cwd.starts_with(bajo)
}

/// The dev's own work still alive under `dir` after its CLI ended
/// (DEV-NO-CIERRA-ESPERANDO), minus the caller's auxiliaries
/// (VIGIA-IGNORA-AUXILIARES): the same filter [`trabajo_en_curso`] applies,
/// without a watched pid (its row is gone once it died), as
/// `(pid, start, command line)` ordered by pid. `es_auxiliar` is the
/// harness adapter's own declaration of which processes are its helpers,
/// never the turn's work; the core names no harness. The filter is per
/// process: a child of an auxiliary (a build started inside one of its
/// terminals) is the turn's work and still counts. Empty when the process
/// table cannot be read: best effort, like `trabajo_in_flight`.
#[must_use]
pub fn trabajo_suelto_con(
    dir: &Path,
    desde: u64,
    es_auxiliar: &dyn Fn(&relay_core::proceso::ProcesoInfo) -> bool,
) -> Vec<(u32, u64, String)> {
    let Some(tabla) = relay_core::proceso::listar() else {
        return Vec::new();
    };
    trabajo_suelto_en_con(&tabla, dir, std::process::id(), desde, es_auxiliar)
}

/// Pure over one process snapshot: see [`trabajo_suelto_con`].
#[must_use]
pub fn trabajo_suelto_en_con(
    tabla: &[relay_core::proceso::ProcesoInfo],
    dir: &Path,
    propio: u32,
    desde: u64,
    es_auxiliar: &dyn Fn(&relay_core::proceso::ProcesoInfo) -> bool,
) -> Vec<(u32, u64, String)> {
    let top = relay_core::fs::canonical(dir).unwrap_or_else(|_| dir.to_path_buf());
    let fuera = relay_core::proceso::ancestros(tabla, propio);
    let mut filas: Vec<(u32, u64, String)> = tabla
        .iter()
        .filter(|p| es_trabajo(p, &top, &fuera, desde) && !es_auxiliar(p))
        .map(|p| (p.pid, p.start_time, p.command_line()))
        .collect();
    filas.sort();
    filas
}

/// Whether `p` is the relay executable itself running `dev_worktree
/// entregar` with `--pedido` exactly `id`: a harness or a shell whose argv
/// merely quotes that command (the dev prompt) is not a delivery, and an id
/// that is only a prefix of another does not match.
fn es_entrega_de(p: &relay_core::proceso::ProcesoInfo, id: &str) -> bool {
    use std::ffi::OsStr;
    let exe = if p.exe.as_os_str().is_empty() {
        p.cmdline.first().map_or_else(PathBuf::new, PathBuf::from)
    } else {
        p.exe.clone()
    };
    let es_relay = exe
        .file_name()
        .is_some_and(|n| n == OsStr::new("relay") || n == OsStr::new("relay.exe"));
    if !es_relay {
        return false;
    }
    let args = &p.cmdline;
    let subcomando = args
        .windows(2)
        .any(|w| w[0] == "dev_worktree" && w[1] == "entregar");
    let pedido = args.windows(2).any(|w| w[0] == "--pedido" && w[1] == id)
        || args.iter().any(|a| a.strip_prefix("--pedido=") == Some(id));
    subcomando && pedido
}

/// Whether anything under `dir` was written within `ventana_s`
/// (VIGIA-SIN-FALSO-CAIDO): recent worktree activity from a dev whose
/// harness session reads dead. The newest mtime is the build-cache LRU
/// clock above, so a dev compiling or testing counts as active. A missing
/// worktree holds no activity.
#[must_use]
pub fn recently_modified(dir: &Path, ventana_s: f64, ahora: f64) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let nuevo = dir_stats(dir).1;
    nuevo > 0.0 && ahora - nuevo <= ventana_s
}

/// Pids of this process and its ancestors in `tabla`: never signalled.
fn own_chain(tabla: &[relay_core::proceso::ProcesoInfo]) -> Vec<u32> {
    relay_core::proceso::ancestros(tabla, std::process::id())
}

/// Pids with their cwd under `dir`, or `None` when the snapshot itself
/// cannot be read (the caller keeps the dir: an unrunnable probe never
/// frees). A process whose cwd the platform does not expose reads as
/// nowhere, like the old probe missing it.
fn live_pids_bajo(dir: &Path) -> Option<Vec<u32>> {
    let top = relay_core::fs::canonical(dir).unwrap_or_else(|_| dir.to_path_buf());
    let tabla = relay_core::proceso::listar()?;
    let chain = own_chain(&tabla);
    let mut pids: Vec<u32> = tabla
        .iter()
        .filter(|p| !chain.contains(&p.pid) && p.cwd.starts_with(&top))
        .map(|p| p.pid)
        .collect();
    pids.sort_unstable();
    pids.dedup();
    Some(pids)
}

/// Pids with their cwd under `dir`.
#[must_use]
pub fn live_pids_under(dir: &Path) -> Vec<u32> {
    live_pids_bajo(dir).unwrap_or_default()
}

/// Does `valor` name the same directory as `dir`? Canonical comparison
/// when both resolve, component comparison otherwise (a trailing slash
/// or a symlinked prefix must not hide the match).
fn mismo_directorio(dir: &Path, valor: &str) -> bool {
    let otro = Path::new(valor.trim_matches('"'));
    if otro.as_os_str().is_empty() {
        return false;
    }
    let canon = |p: &Path| relay_core::fs::canonical(p).unwrap_or_else(|_| p.to_path_buf());
    canon(dir) == canon(otro)
}

/// Whether any live process outside this process's own chain carries
/// `CARGO_TARGET_DIR` naming `dir` (the shared build cache is being
/// written right now). Best-effort by platform: the environment comes
/// from the snapshot where the platform exposes it (Linux reads
/// `/proc/<pid>/environ` inside `sysinfo`; macOS exposes no foreign
/// environ — a miss never deletes anything by itself, it only fails to
/// add this protection; the slot-holder check in `cupo_maquina` is the
/// primary guard). Any probe failure reads as "not found" for this
/// guard alone.
#[must_use]
pub fn proceso_usa_cargo_target_dir(dir: &Path) -> bool {
    let Some(tabla) = relay_core::proceso::listar() else {
        return false;
    };
    let chain = own_chain(&tabla);
    tabla
        .iter()
        .filter(|p| !chain.contains(&p.pid))
        .flat_map(|p| &p.environ)
        .filter_map(|par| par.strip_prefix("CARGO_TARGET_DIR="))
        .any(|valor| mismo_directorio(dir, valor.trim_end_matches(';')))
}

/// Lists `(pid, cwd)` rows and signals processes: the seam the process
/// cleanup runs on, so tests drive it without touching real processes.
pub trait ProcessTable {
    fn list(&self) -> Option<Vec<(u32, PathBuf)>>;
    fn signal(&self, pid: u32, kill: bool) -> bool;
}

/// Production table: one `sysinfo` snapshot through the process owner;
/// this process and its ancestors never show up in the listing.
pub struct SystemProcesses;

impl ProcessTable for SystemProcesses {
    fn list(&self) -> Option<Vec<(u32, PathBuf)>> {
        let tabla = relay_core::proceso::listar()?;
        let chain = own_chain(&tabla);
        Some(
            tabla
                .into_iter()
                .filter(|p| !chain.contains(&p.pid) && !p.cwd.as_os_str().is_empty())
                .map(|p| (p.pid, p.cwd))
                .collect(),
        )
    }
    fn signal(&self, pid: u32, kill: bool) -> bool {
        let Ok(pid) = i32::try_from(pid) else {
            return false;
        };
        if kill {
            relay_core::proceso::senal_dura(pid)
        } else {
            relay_core::proceso::senal_suave(pid);
            true
        }
    }
}

/// Ends processes with their cwd under `dir`: SIGTERM, `grace`, then
/// SIGKILL to the survivors, which it returns. Best-effort: listing or
/// signalling failures never fail the caller (a failed signal is a
/// warning on stderr).
pub fn terminate_inside(dir: &Path, ps: &dyn ProcessTable, grace: Duration) -> Vec<u32> {
    let top = relay_core::fs::canonical(dir).unwrap_or_else(|_| dir.to_path_buf());
    let inside = || {
        ps.list().map(|rows| {
            let mut pids: Vec<u32> = rows
                .into_iter()
                .filter(|(_, cwd)| cwd.starts_with(&top))
                .map(|(pid, _)| pid)
                .collect();
            pids.sort_unstable();
            pids.dedup();
            pids
        })
    };
    let send = |pid, kill| {
        if !ps.signal(pid, kill) {
            eprintln!("warning: signal to {pid} failed");
        }
    };
    let Some(mut pids) = inside().filter(|p| !p.is_empty()) else {
        return Vec::new();
    };
    pids.iter().for_each(|&p| send(p, false));
    std::thread::sleep(grace);
    let alive = inside().unwrap_or_default();
    pids.retain(|p| alive.contains(p));
    pids.iter().for_each(|&p| send(p, true));
    pids
}

/// [`terminate_inside`] over the real process table with a short grace.
pub fn terminate_under(dir: &Path) -> Vec<u32> {
    terminate_inside(dir, &SystemProcesses, Duration::from_millis(250))
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

/// The launch entry and receipt of one request, if both still match.
fn entry_and_receipt(root: &Path, id: &str, git: &dyn Git) -> Option<(Value, Value)> {
    let entry = relay_engine_base::lanzamiento::entrada(root, id, git).ok()?;
    let receipt = relay_engine_base::receipt_base::show(root, id)?;
    Some((entry, receipt))
}

/// `delivered` effect: the dev's processes go once the session is idle, and
/// then the declared build output goes too (nobody works in the worktree
/// anymore, and the disk guard already stopped the launcher twice); tracked
/// files and commits stay. A live session keeps everything, as before.
/// Never fails: the receipt is already written, the effect is best-effort.
/// `puerto` is the harness port to ask (`None` answers nothing, so a
/// named session reads `NoConsultable`); production passes
/// `puerto_real(root)`.
pub fn on_delivered(
    root: &Path,
    id: &str,
    git: &dyn Git,
    puerto: Option<&dyn crate::lanzador::encolar::Puerto>,
) -> Value {
    let Some((entry, _)) = entry_and_receipt(root, id, git) else {
        return json!({"freed": [], "kept": "no launch entry"});
    };
    match crate::reacciones::viveza_de(&entry, puerto, pid_vivo_real, relay_core::proceso::sigue) {
        crate::reacciones::Viveza::Viva => {
            return json!({"freed": [], "kept": SESION_EN_CURSO});
        }
        crate::reacciones::Viveza::NoConsultable(_) => {
            return json!({"freed": [], "kept": HARNESS_NO_CONSULTABLE});
        }
        crate::reacciones::Viveza::Muerta => {}
    }
    let project = PathBuf::from(text(&entry, "project"));
    let dir = PathBuf::from(text(&entry, "directory"));
    let pids = terminate_under(&dir);
    let mut freed = vec!["processes"];
    // Build output is regenerable (sccache covers a rebuild): it goes once
    // no process works under the worktree anymore. Anything still running
    // keeps it, fail closed.
    if live_pids_under(&dir).is_empty() && !on_pr_registered(&project, &dir).is_empty() {
        freed.push("build_dirs");
    }
    json!({"freed": freed, "pids": pids, "kept": Value::Null})
}

/// Frees the declared build output of one worktree (criterion 2: PR
/// registered; tracked files intact). Never fails the registration.
pub fn on_pr_registered(project: &Path, directory: &Path) -> Vec<String> {
    let dirs = relay_config::leer(project)
        .map(|c| build_dirs(&c))
        .unwrap_or_default();
    remove_build_dirs(directory, &dirs)
}

/// Deletes the local branch ref at `tip`; false when there is nothing to
/// delete or git refuses. The caller already cleared the porcelain guard.
fn delete_branch_ref(git: &dyn Git, project: &Path, branch: &str, tip: &str) -> bool {
    !tip.is_empty()
        && git
            .correr(
                project,
                &["update-ref", "-d", &format!("refs/heads/{branch}"), tip],
            )
            .is_ok()
}

/// Where the kept-reason memory lives: the motor state of the gestion
/// (`<gestion>/.sesiones/motor/`), or under `root` itself when `root` is
/// not a gestion's `inbox` (the unit fixtures pass their temp root).
fn poda_state_path(root: &Path) -> PathBuf {
    let base = if root.file_name().is_some_and(|n| n == "inbox") {
        root.parent().unwrap_or(root)
    } else {
        root
    };
    base.join(".sesiones")
        .join(relay_engine_base::instalacion::DIR_ESTADO)
        .join("poda-kept.json")
}

/// The last reported kept reason per request, across ticks.
///
/// `reconcile_terminal_con_tope` runs every tick and a kept worktree would repeat
/// its line in `motor.log` forever. The memory persists under the motor
/// state dir: a kept reason is reported only when it changes (or first
/// appears); a freed request forgets its reason, so a later keep reports
/// again. A corrupt or missing memory reports again (visible beats
/// silent) and the next save rewrites it.
struct KeptMemory {
    ruta: PathBuf,
    por_id: BTreeMap<String, String>,
    sucio: bool,
}

/// Seconds a kept worktree without changes goes without a git re-check
/// (MOTOR-PASADA-BARATA §5).
pub const INTERVALO_PODA_S: f64 = 600.0;

/// Last review of a kept worktree: its mtime then, and when (`ahora`).
#[derive(Debug, Default, Clone)]
struct Revision {
    mtime_ms: u128,
    revisado: f64,
}

/// Which kept worktrees were already reviewed, with their mtime: a kept
/// worktree whose directory did not change is not re-checked with git
/// until [`INTERVALO_PODA_S`] passes. Lives beside the kept-reason memory
/// (`poda-revision.json`).
struct PodaRevision {
    ruta: PathBuf,
    por_id: BTreeMap<String, Revision>,
    sucio: bool,
}

impl PodaRevision {
    fn cargar(root: &Path) -> Self {
        let ruta = poda_revision_path(root);
        let por_id = std::fs::read_to_string(&ruta)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| {
                v.as_object().map(|m| {
                    m.iter()
                        .filter_map(|(id, e)| {
                            Some((
                                id.clone(),
                                Revision {
                                    mtime_ms: e.get("mtime_ms")?.as_u64()? as u128,
                                    revisado: e.get("revisado")?.as_f64()?,
                                },
                            ))
                        })
                        .collect()
                })
            })
            .unwrap_or_default();
        PodaRevision {
            ruta,
            por_id,
            sucio: false,
        }
    }

    /// Whether `id` was kept with this same `mtime` less than
    /// [`INTERVALO_PODA_S`] ago: its git re-check can wait.
    fn fresca(&self, id: &str, mtime_ms: u128, ahora: f64) -> bool {
        self.por_id
            .get(id)
            .is_some_and(|r| r.mtime_ms == mtime_ms && ahora - r.revisado < INTERVALO_PODA_S)
    }

    fn anotar(&mut self, id: &str, mtime_ms: u128, ahora: f64) {
        let nueva = Revision {
            mtime_ms,
            revisado: ahora,
        };
        let cambia = self
            .por_id
            .get(id)
            .is_none_or(|r| r.mtime_ms != nueva.mtime_ms || r.revisado != nueva.revisado);
        if cambia {
            self.por_id.insert(id.to_string(), nueva);
            self.sucio = true;
        }
    }

    fn olvidar(&mut self, id: &str) {
        if self.por_id.remove(id).is_some() {
            self.sucio = true;
        }
    }

    fn guardar(&self) {
        if !self.sucio {
            return;
        }
        let mut mapa = serde_json::Map::new();
        for (id, r) in &self.por_id {
            mapa.insert(
                id.clone(),
                serde_json::json!({"mtime_ms": r.mtime_ms as u64, "revisado": r.revisado}),
            );
        }
        let _ =
            relay_core::fs::write_atomic(&self.ruta, serde_json::Value::Object(mapa).to_string());
    }
}

/// Where the poda revision memory lives (next to the kept-reason memory).
fn poda_revision_path(root: &Path) -> PathBuf {
    let base = if root.file_name().is_some_and(|n| n == "inbox") {
        root.parent().unwrap_or(root)
    } else {
        root
    };
    base.join(".sesiones")
        .join(relay_engine_base::instalacion::DIR_ESTADO)
        .join("poda-revision.json")
}

/// Directory mtime in milliseconds since the epoch, or `None` when the
/// directory cannot be statted.
fn mtime_ms(dir: &Path) -> Option<u128> {
    use std::time::UNIX_EPOCH;
    std::fs::symlink_metadata(dir)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis())
}

impl KeptMemory {
    fn cargar(root: &Path) -> Self {
        let ruta = poda_state_path(root);
        let por_id = std::fs::read_to_string(&ruta)
            .ok()
            .and_then(|t| serde_json::from_str::<BTreeMap<String, String>>(&t).ok())
            .unwrap_or_default();
        KeptMemory {
            ruta,
            por_id,
            sucio: false,
        }
    }

    /// The outcome line for `id`, unless the same kept reason was already
    /// reported on an earlier tick.
    fn informa(&mut self, id: &str, out: &Value) -> Option<String> {
        if let Some(kept) = out
            .get("kept")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            if self.por_id.get(id).is_some_and(|previo| previo == kept) {
                return None;
            }
            self.por_id.insert(id.to_string(), kept.to_string());
            self.sucio = true;
            return outcome_line(id, out);
        }
        if self.por_id.remove(id).is_some() {
            self.sucio = true;
        }
        outcome_line(id, out)
    }

    fn guardar(&self) {
        if !self.sucio {
            return;
        }
        let texto = serde_json::to_string(&self.por_id).unwrap_or_default();
        let _ = relay_core::fs::write_atomic(&self.ruta, texto);
    }
}

/// One report line for a terminal effect: what was freed, or what was kept
/// and why. `None` when nothing happened at all.
fn outcome_line(id: &str, out: &Value) -> Option<String> {
    if let Some(kept) = out
        .get("kept")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return Some(format!("recursos {id}: kept {kept}"));
    }
    out.get("freed")
        .and_then(Value::as_array)
        .filter(|f| !f.is_empty())
        .map(|_| format!("recursos {id}: freed {}", out["freed"]))
}

/// Terminal effect (PODA-PAREJA): a receipt that reached `closed`,
/// `discarded`/`descartado` or `superseded` by ANY path (close, discard,
/// motor, a repair through the single writer) retires its worktree and
/// local branch here, once, under the same guards as `cerrar`: a live
/// session or uncommitted changes keep the worktree with the reason named.
/// An unpushed, unintegrated commit keeps only the branch (criterion 3).
/// Kept worktrees still lose their declared `build_dirs` first,
/// best-effort. Removal goes through `relay_git::worktree::remove`, the
/// one retirement primitive — no second path.
pub fn on_terminal(
    root: &Path,
    id: &str,
    git: &dyn Git,
    puerto: Option<&dyn crate::lanzador::encolar::Puerto>,
) -> Value {
    let Some((entry, receipt)) = entry_and_receipt(root, id, git) else {
        return json!({"freed": [], "kept": "no launch entry"});
    };
    let project = PathBuf::from(text(&entry, "project"));
    let dir = PathBuf::from(text(&entry, "directory"));
    match crate::reacciones::viveza_de(&entry, puerto, pid_vivo_real, relay_core::proceso::sigue) {
        crate::reacciones::Viveza::Viva => {
            // A live session keeps the worktree, but build output is regenerable:
            // it goes first, best-effort, and never fails the transition.
            let build = on_pr_registered(&project, &dir);
            let mut freed = Vec::new();
            if !build.is_empty() {
                freed.push("build_dirs");
            }
            return json!({"freed": freed, "kept": SESION_EN_CURSO});
        }
        crate::reacciones::Viveza::NoConsultable(_) => {
            return json!({"freed": [], "kept": HARNESS_NO_CONSULTABLE});
        }
        crate::reacciones::Viveza::Muerta => {}
    }
    let branch = text(&entry, "branch").to_string();
    let base = text(&receipt, "base").to_string();
    if branch.is_empty() || base.is_empty() {
        let build = on_pr_registered(&project, &dir);
        let mut freed = Vec::new();
        if !build.is_empty() {
            freed.push("build_dirs");
        }
        return json!({"freed": freed, "kept": "receipt without branch or base"});
    }
    let keep_branch = unpushed_unintegrated(git, &project, &branch, &base);
    let mut freed = vec!["processes"];
    let build = on_pr_registered(&project, &dir);
    if !build.is_empty() {
        freed.push("build_dirs");
    }
    // `cerrar` guard: uncommitted changes keep the worktree (and nobody is
    // terminated under it). A git failure reads as dirty: fail closed.
    if dir.is_dir() && crate::delivery::dirty(git, &dir).is_err() {
        freed.retain(|f| *f != "processes");
        return json!({"freed": freed, "kept": "uncommitted changes in the worktree"});
    }
    terminate_under(&dir);
    let temp = remove_temp_dirs(id);
    if !temp.is_empty() {
        freed.push("temp_dirs");
    }
    let reference = format!("refs/heads/{branch}");
    let tip = git
        .correr(&project, &["rev-parse", &reference])
        .map(|t| t.trim().to_string())
        .unwrap_or_default();
    if dir.is_dir() {
        let porcelain = git
            .correr(&project, &["worktree", "list", "--porcelain"])
            .unwrap_or_default();
        let held = relay_request::retiro::guardia_porcelana(
            &porcelain,
            &reference,
            Some(&dir.to_string_lossy()),
        );
        if let Some(other) = held {
            return json!({"freed": freed, "kept": format!("branch still checked out at {other}")});
        }
        relay_gate::tree::return_worktree_dependencies(
            &project,
            &dir,
            crate::lanzador::cupo_maquina::tope(relay_engine_base::cupo::Tipo::Dev),
        );
        if relay_git::worktree::remove(git, &project, &dir).is_err() {
            return json!({"freed": freed, "kept": "worktree remove refused"});
        }
        freed.push("worktree");
    }
    if keep_branch {
        return json!({"freed": freed, "kept": BRANCH_KEPT});
    }
    if delete_branch_ref(git, &project, &branch, &tip) {
        freed.push("branch");
    }
    json!({"freed": freed, "kept": Value::Null})
}

/// What the transition's retire effect did: one line for `motor.log` and,
/// when the worktree was kept, the notice for its PM.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Retiro {
    /// Line for the motor log (never empty).
    pub linea: String,
    /// Notice for the PM when nothing was removed.
    pub aviso: Option<String>,
}

/// Commits reachable from `tip` but from no remote ref, abbreviated; empty
/// when the tip already reached some remote. A git failure names the tip
/// itself: fail closed, the retire never reads as safe.
fn commits_fuera_de_remoto(git: &dyn Git, project: &Path, tip: &str) -> Vec<String> {
    if tip.is_empty() {
        return Vec::new();
    }
    match git.correr(
        project,
        &["rev-list", "--abbrev-commit", tip, "--not", "--remotes"],
    ) {
        Ok(salida) => salida
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect(),
        Err(_) => vec![tip.to_string()],
    }
}

/// The retire effect of a terminal transition (WORKTREE-AL-CERRAR): the
/// request's worktree, its `target` and its local branch go only when the
/// tree is clean and its tip reached some remote. Otherwise nothing is
/// removed: the notice names the path and the commits outside every remote,
/// so the PM can push or discard them. Idempotent: a missing worktree and
/// branch complete the retire.
pub fn retirar_de_transicion(
    root: &Path,
    id: &str,
    git: &dyn Git,
    puerto: Option<&dyn crate::lanzador::encolar::Puerto>,
) -> Retiro {
    let Some((entry, receipt)) = entry_and_receipt(root, id, git) else {
        return Retiro {
            linea: format!("retirar {id}: sin lanzamiento"),
            aviso: None,
        };
    };
    let project = PathBuf::from(text(&entry, "project"));
    let dir = PathBuf::from(text(&entry, "directory"));
    let branch = text(&entry, "branch").to_string();
    let referencia = format!("refs/heads/{branch}");
    let rama_existe = !branch.is_empty()
        && git
            .correr(&project, &["rev-parse", "--verify", &referencia])
            .is_ok();
    if !dir.is_dir() && !rama_existe {
        return Retiro {
            linea: format!("retirar {id}: ya retirado"),
            aviso: None,
        };
    }
    let ticket = {
        let t = text(&receipt, "ticket");
        if t.is_empty() {
            id.to_string()
        } else {
            t.to_string()
        }
    };
    let conserva = |motivo: &str, commits: &[String]| Retiro {
        linea: format!("retirar {id}: conservado ({motivo})"),
        aviso: Some(format!(
            "[aviso] {ticket}: el worktree de {id} se conserva: {motivo} ({}).{} Haz push o \
             descarta; al reintentar se retira.",
            dir.display(),
            if commits.is_empty() {
                String::new()
            } else {
                format!(" Commits fuera de remoto: {}.", commits.join(" "))
            }
        )),
    };
    match crate::reacciones::viveza_de(&entry, puerto, pid_vivo_real, relay_core::proceso::sigue) {
        crate::reacciones::Viveza::Viva => return conserva(SESION_EN_CURSO, &[]),
        crate::reacciones::Viveza::NoConsultable(_) => {
            return conserva(HARNESS_NO_CONSULTABLE, &[])
        }
        crate::reacciones::Viveza::Muerta => {}
    }
    let tip = if rama_existe {
        git.correr(&project, &["rev-parse", &referencia])
            .map(|t| t.trim().to_string())
            .unwrap_or_default()
    } else {
        git.correr(&dir, &["rev-parse", "HEAD"])
            .map(|t| t.trim().to_string())
            .unwrap_or_default()
    };
    let fuera = commits_fuera_de_remoto(git, &project, &tip);
    // Uncommitted changes keep the worktree: a git failure reads as dirty.
    // Any commit outside the remotes rides along in the notice.
    if dir.is_dir() && crate::delivery::dirty(git, &dir).is_err() {
        return conserva("uncommitted changes in the worktree", &fuera);
    }
    if !fuera.is_empty() {
        return conserva("commits fuera de algún remoto", &fuera);
    }
    let mut hecho: Vec<&str> = Vec::new();
    if dir.is_dir() {
        terminate_under(&dir);
        let _ = on_pr_registered(&project, &dir);
        let _ = liberar_target(&dir);
        relay_gate::tree::return_worktree_dependencies(
            &project,
            &dir,
            crate::lanzador::cupo_maquina::tope(relay_engine_base::cupo::Tipo::Dev),
        );
        if relay_git::worktree::remove(git, &project, &dir).is_err() {
            return conserva("worktree remove refused", &[]);
        }
        hecho.push("worktree");
    }
    if rama_existe {
        let porcelain = git
            .correr(&project, &["worktree", "list", "--porcelain"])
            .unwrap_or_default();
        if let Some(otro) = relay_request::retiro::guardia_porcelana(
            &porcelain,
            &referencia,
            Some(&dir.to_string_lossy()),
        ) {
            return Retiro {
                linea: format!("retirar {id}: rama conservada (sigue en checkout en {otro})"),
                aviso: Some(format!(
                    "[aviso] {ticket}: la rama {referencia} de {id} se conserva: sigue en \
                     checkout en {otro}."
                )),
            };
        }
        if delete_branch_ref(git, &project, &branch, &tip) {
            hecho.push("branch");
        } else {
            return conserva("git rechazo el borrado de la rama", &[]);
        }
    }
    Retiro {
        linea: format!("retirar {id}: retirado ({})", hecho.join(", ")),
        aviso: None,
    }
}

/// The `superseded` name callers already use (`entregar`, the launcher
/// supersede): the same terminal effect, now for every final state.
pub fn on_superseded(
    root: &Path,
    id: &str,
    git: &dyn Git,
    puerto: Option<&dyn crate::lanzador::encolar::Puerto>,
) -> Value {
    on_terminal(root, id, git, puerto)
}

/// One worktree the sweep sees.
pub struct Candidate {
    /// Worktree directory.
    pub directory: PathBuf,
    /// Owning request, when its marker names one.
    pub request: Option<String>,
    /// Receipt status, when it has one.
    pub status: Option<String>,
}

/// One sweep row: what the sweep would do and why.
pub struct Row {
    pub directory: PathBuf,
    pub request: Option<String>,
    /// Receipt status, or `no-receipt`.
    pub state: String,
    /// `free-processes`, `free-build-dirs`, `free-all` or `keep`.
    pub action: String,
    /// Why a row is kept, or why a freed row qualified.
    pub reason: Option<String>,
}

/// Pure sweep plan over the candidates (criterion 8).
///
/// Terminal receipts and worktrees with no receipt and no live process are
/// freed with the same fail-closed rules as the transitions; `delivered`
/// only frees processes once idle.
#[must_use]
pub fn plan_sweep(
    candidates: Vec<Candidate>,
    alive: &dyn Fn(&Path) -> bool,
    unpushed: &dyn Fn(&str) -> bool,
) -> Vec<Row> {
    let mut rows = Vec::new();
    for cand in candidates {
        let state = cand
            .status
            .clone()
            .unwrap_or_else(|| "no-receipt".to_string());
        let is_alive = alive(&cand.directory);
        let row = if is_terminal(&state) {
            if is_alive {
                Row {
                    directory: cand.directory,
                    request: cand.request,
                    state,
                    action: "keep".to_string(),
                    reason: Some("live session in the worktree".to_string()),
                }
            } else if cand.request.as_ref().is_some_and(|id| unpushed(id)) {
                Row {
                    directory: cand.directory,
                    request: cand.request,
                    state,
                    action: "free-worktree".to_string(),
                    reason: Some(BRANCH_KEPT.to_string()),
                }
            } else {
                Row {
                    directory: cand.directory,
                    request: cand.request,
                    state,
                    action: "free-all".to_string(),
                    reason: None,
                }
            }
        } else if state == "delivered" {
            if is_alive {
                Row {
                    directory: cand.directory,
                    request: cand.request,
                    state,
                    action: "keep".to_string(),
                    reason: Some("live session in the worktree".to_string()),
                }
            } else {
                Row {
                    directory: cand.directory,
                    request: cand.request,
                    state,
                    action: "free-processes".to_string(),
                    reason: None,
                }
            }
        } else if state == "no-receipt" {
            if is_alive {
                Row {
                    directory: cand.directory,
                    request: cand.request,
                    state,
                    action: "keep".to_string(),
                    reason: Some("live process, no receipt to judge by".to_string()),
                }
            } else {
                Row {
                    directory: cand.directory,
                    request: cand.request,
                    state,
                    action: "free-all".to_string(),
                    reason: None,
                }
            }
        } else {
            Row {
                directory: cand.directory,
                request: cand.request,
                state,
                action: "keep".to_string(),
                reason: Some("request still open".to_string()),
            }
        };
        rows.push(row);
    }
    rows
}

/// Cap of worktree retirements one motor pass performs (the ticket's N):
/// removals are the expensive step, so the pass stops once it retired
/// `tope` worktrees. Kept worktrees are evaluated but never consume the
/// cap, so a removable worktree behind any number of kept ones is still
/// reached in the same pass. A kept worktree whose directory did not
/// change skips its git re-check until [`INTERVALO_PODA_S`] passes.
pub const PRUNE_PASS_CAP: usize = 10;

/// Outcome of one prune pass: motor-log lines only. A kept worktree is
/// a recorded fact (its line, with the reason); it never writes a
/// mailbox row (AVISOS-SOLO-ACCION).
#[derive(Debug, Default)]
pub struct PruneOutcome {
    /// One line per retirement or newly kept worktree, for `motor.log`.
    pub lines: Vec<String>,
    /// Worktrees retired against the pass cap (kept worktrees are
    /// evaluated but never consume it).
    pub reviewed: usize,
}

/// Whether a terminal outcome retired the worktree: the pass cap
/// counts these only, so kept worktrees never starve the ones behind.
fn retired_worktree(out: &Value) -> bool {
    out.get("freed")
        .and_then(Value::as_array)
        .is_some_and(|f| f.iter().any(|x| x == "worktree"))
}

/// Terminal receipts whose worktree outlived its transition effect.
///
/// The effect runs on the transition, but fails closed while the dev's
/// session is still alive (a relaunch supersedes a running dev), the
/// worktree is dirty, or a `worktree remove` is refused; nothing retried
/// it, so those worktrees stayed forever. The motor calls this on each
/// pass: only final receipts (either spelling) whose `directory` still
/// exists get the same terminal effect again, under the same guards.
/// Returns one line per request that freed something or was kept, naming
/// the reason — a kept worktree is reported, never silent; an unchanged
/// kept reason is not reported again on the next ticks (see
/// [`KeptMemory`]). Unreadable receipts reconcile nothing: absence must
/// never read as final (the sweep's fail-closed rule, same reader).
/// The pass retires at most `tope` worktrees: kept ones are evaluated
/// but never consume the cap, so a removable worktree behind any number
/// of kept ones is still reached in the same pass.
pub fn reconcile_terminal_con_tope(
    root: &Path,
    git: &dyn Git,
    puerto: Option<&dyn crate::lanzador::encolar::Puerto>,
    ahora: f64,
    tope: usize,
) -> PruneOutcome {
    let Ok(recibos) = relay_log::receipts_at_strict(root) else {
        return PruneOutcome::default();
    };
    let mut salida = PruneOutcome::default();
    let mut memoria = KeptMemory::cargar(root);
    let mut revision = PodaRevision::cargar(root);
    for (id, receipt) in recibos {
        if !is_terminal(text(&receipt, "status")) {
            continue;
        }
        let dir = text(&receipt, "directory");
        if dir.is_empty() || !Path::new(dir).is_dir() {
            continue;
        }
        if let Some(mtime) = mtime_ms(Path::new(dir)) {
            if revision.fresca(&id, mtime, ahora) {
                continue;
            }
            if salida.reviewed >= tope {
                break;
            }
            let out = on_terminal(root, &id, git, puerto);
            if retired_worktree(&out) {
                salida.reviewed += 1;
                revision.olvidar(&id);
            } else {
                revision.anotar(&id, mtime, ahora);
            }
            if let Some(line) = memoria.informa(&id, &out) {
                salida.lines.push(line);
            }
            continue;
        }
        if salida.reviewed >= tope {
            break;
        }
        let out = on_terminal(root, &id, git, puerto);
        if retired_worktree(&out) {
            salida.reviewed += 1;
        }
        if let Some(line) = memoria.informa(&id, &out) {
            salida.lines.push(line);
        }
    }
    memoria.guardar();
    revision.guardar();
    salida
}

/// Ids judged final without walking the mailbox queue: a terminal
/// receipt in the legible map the sweep already holds (a discard lands
/// there as a terminal receipt row), or a launch-log record whose
/// status is final. A merely launched request — the fresh dev that has
/// not committed yet — is in neither set: its record is still open. One
/// pass over the map and the log for the whole sweep.
fn ids_con_entrada_final(
    root: &Path,
    receipts: &BTreeMap<String, Value>,
) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    for (id, receipt) in receipts {
        if is_terminal(text(receipt, "status")) {
            out.insert(id.clone());
        }
    }
    for registro in relay_log::launches_at(root) {
        if registro
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(is_terminal)
        {
            let id = text(&registro, "id");
            if !id.is_empty() {
                out.insert(id.to_string());
            }
        }
    }
    out
}

/// What an orphan's own evidence proves about its request: a final
/// receipt already judged it, a final launch entry proves the launch
/// ended without one. Neither is the fresh dev's open entry.
#[derive(Clone, Copy)]
struct OrphanProof<'a> {
    receipt_final: bool,
    launch_final: bool,
    harness: Option<&'a str>,
    /// The dev process the launch recorded (`dev: {pid, inicio}`), when
    /// the marker or the receipt carries it.
    dev: Option<&'a Value>,
    puerto: Option<&'a dyn crate::lanzador::encolar::Puerto>,
}

/// Retires one orphan worktree from its marker/receipt fields, under the
/// terminal guards. Without a receipt the branch tip must already be in
/// `origin/main` (nothing is lost) *and* prove the request is over: an
/// own commit above `base` (`tip != base`) or a final launch entry. A
/// freshly launched dev sits exactly at `base` with an open entry, so
/// that shape is kept; an absent `session` field is likewise unknown
/// evidence and keeps the worktree (an explicitly empty session is the
/// recorded "dev is gone" and proceeds). With a final receipt an
/// unpushed, unintegrated tip keeps the branch. Returns the outcome as
/// JSON.
fn retire_orphan(
    git: &dyn Git,
    project: &Path,
    dir: &Path,
    branch: &str,
    base: &str,
    session: Option<&Value>,
    proof: OrphanProof<'_>,
) -> Value {
    if matches!(session, None | Some(Value::Null)) {
        return json!({"freed": [], "kept": "session unknown in the worktree marker"});
    }
    let registro = json!({
        "session": session.cloned().unwrap_or(Value::Null),
        "harness": proof.harness,
        "dev": proof.dev.cloned().unwrap_or(Value::Null),
    });
    match crate::reacciones::viveza_de(
        &registro,
        proof.puerto,
        pid_vivo_real,
        relay_core::proceso::sigue,
    ) {
        crate::reacciones::Viveza::Viva => {
            return json!({"freed": [], "kept": SESION_EN_CURSO});
        }
        crate::reacciones::Viveza::NoConsultable(_) => {
            return json!({"freed": [], "kept": HARNESS_NO_CONSULTABLE});
        }
        crate::reacciones::Viveza::Muerta => {}
    }
    if crate::delivery::dirty(git, dir).is_err() {
        return json!({"freed": [], "kept": "uncommitted changes in the worktree"});
    }
    let reference = format!("refs/heads/{branch}");
    let tip = if branch.is_empty() {
        git.correr(dir, &["rev-parse", "HEAD"])
            .map(|t| t.trim().to_string())
            .unwrap_or_default()
    } else {
        git.correr(project, &["rev-parse", &reference])
            .map(|t| t.trim().to_string())
            .unwrap_or_default()
    };
    if !proof.receipt_final {
        let in_main = !tip.is_empty() && relay_git::en_main(git, project, &tip);
        if !in_main {
            return json!({"freed": [], "kept": "branch not in origin/main"});
        }
        // In main is not enough: a dev launched moments ago also sits in
        // main (its tip *is* the base, no own commit yet). Only an own
        // commit above base, or a final launch entry, proves the request
        // is over rather than just starting.
        let own_commit = !base.is_empty() && !tip.is_empty() && tip != base;
        if !own_commit && !proof.launch_final {
            return json!({"freed": [], "kept": "no own commit above base and no final launch entry"});
        }
    }
    let keep_branch = proof.receipt_final
        && !branch.is_empty()
        && unpushed_unintegrated(git, project, branch, base);
    if !branch.is_empty() {
        let porcelain = git
            .correr(project, &["worktree", "list", "--porcelain"])
            .unwrap_or_default();
        if let Some(other) = relay_request::retiro::guardia_porcelana(
            &porcelain,
            &reference,
            Some(&dir.to_string_lossy()),
        ) {
            return json!({"freed": [], "kept": format!("branch still checked out at {other}")});
        }
    }
    terminate_under(dir);
    relay_gate::tree::return_worktree_dependencies(
        project,
        dir,
        crate::lanzador::cupo_maquina::tope(relay_engine_base::cupo::Tipo::Dev),
    );
    if relay_git::worktree::remove(git, project, dir).is_err() {
        return json!({"freed": ["processes"], "kept": "worktree remove refused"});
    }
    let mut freed = vec!["processes", "worktree"];
    if keep_branch {
        return json!({"freed": freed, "kept": BRANCH_KEPT});
    }
    if !branch.is_empty() && delete_branch_ref(git, project, branch, &tip) {
        freed.push("branch");
    }
    json!({"freed": freed, "kept": Value::Null})
}

/// Orphan sweep (PODA-PAREJA), once per motor tick over the managed
/// worktrees of `project` (both roots of
/// [`relay_core::fs::worktrees_roots`] while the legacy one drains):
/// a worktree whose receipt is final retires under the terminal guards
/// (through the launch entry when one stands, through its marker/receipt
/// fields when it does not); a worktree with no receipt retires only when
/// its branch tip is already in `origin/main` and the request is proven
/// over (own commit above base, or a final launch entry — see
/// `retire_orphan`). Line worktrees and open requests are left alone;
/// unmanaged directories (no marker, no receipt) are never touched.
/// Returns one line per retirement or keep, with the reason — what could
/// not be retired is reported, never silent; an unchanged kept reason is
/// not reported again on the next ticks (see [`KeptMemory`]).
///
/// Fail closed on the receipts themselves: when they cannot be read the
/// sweep is empty and retires nothing. An unreadable event base used to
/// answer an empty map, so every worktree looked receipt-less — and a
/// dev launched moments earlier, still at its base tip (= main), was
/// swept and had its processes terminated.
/// The pass retires at most `tope` worktrees: kept ones are evaluated
/// but never consume the cap, and a recently reviewed kept worktree
/// skips its git re-check until [`INTERVALO_PODA_S`] passes.
pub fn sweep_orphans_con_tope(
    root: &Path,
    project: &Path,
    git: &dyn Git,
    puerto: Option<&dyn crate::lanzador::encolar::Puerto>,
    ahora: f64,
    tope: usize,
) -> PruneOutcome {
    // Both roots count while the legacy one drains (the list is owned
    // by `relay_core::fs`); no readable root at all keeps the pass
    // empty, exactly as a missing root did before.
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut alguna_raiz = false;
    for raiz in relay_core::fs::worktrees_roots(project) {
        if let Ok(rd) = std::fs::read_dir(&raiz) {
            alguna_raiz = true;
            dirs.extend(rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
        }
    }
    if !alguna_raiz {
        return PruneOutcome::default();
    }
    let Ok(receipts) = relay_log::receipts_at_strict(root) else {
        return PruneOutcome::default();
    };
    dirs.sort();
    dirs.dedup();
    let mut salida = PruneOutcome::default();
    let mut memoria = KeptMemory::cargar(root);
    let mut revision = PodaRevision::cargar(root);
    let finales_lanzamiento = ids_con_entrada_final(root, &receipts);
    for dir in dirs {
        let nombre_dir = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Line worktrees (`linea-<name>`) close with their line, not here.
        if nombre_dir.starts_with("linea-") {
            continue;
        }
        let marker = crate::delivery::marker(&dir).ok().flatten();
        let id = marker
            .as_ref()
            .and_then(|m| m.get("id"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| nombre_dir.clone());
        // A recently reviewed kept worktree skips its git re-check; it
        // never consumed the cap either way.
        let mtime = mtime_ms(&dir);
        if let Some(mtime) = mtime {
            if revision.fresca(&id, mtime, ahora) {
                continue;
            }
        }
        let receipt = receipts.get(&id);
        // Two repositories with the same name share the new root: a
        // worktree whose marker (else receipt) names another project
        // is not this sweep's to touch, whatever folder it stands in.
        let dueno = marker
            .as_ref()
            .and_then(|m| m.get("project"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                receipt
                    .and_then(|r| r.get("project"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            });
        if let Some(dueno) = dueno {
            if !relay_core::fs::misma_ruta(Path::new(dueno), project) {
                continue;
            }
        }
        let Some(receipt) = receipt else {
            // No receipt: only a managed worktree (its marker stands) whose
            // branch already reached main may go.
            let Some(marker) = &marker else {
                continue;
            };
            if salida.reviewed >= tope {
                break;
            }
            let proyecto = PathBuf::from(text(marker, "project"));
            let out = retire_orphan(
                git,
                &proyecto,
                &dir,
                text(marker, "branch"),
                text(marker, "base"),
                marker.get("session"),
                OrphanProof {
                    receipt_final: false,
                    launch_final: finales_lanzamiento.contains(&id),
                    harness: marker.get("harness").and_then(Value::as_str),
                    dev: marker.get("dev"),
                    puerto,
                },
            );
            if retired_worktree(&out) {
                salida.reviewed += 1;
                revision.olvidar(&id);
            } else if let Some(mtime) = mtime {
                revision.anotar(&id, mtime, ahora);
            }
            if let Some(line) = memoria.informa(&id, &out) {
                salida.lines.push(line);
            }
            continue;
        };
        if !is_terminal(text(receipt, "status")) {
            continue;
        }
        if salida.reviewed >= tope {
            break;
        }
        if relay_engine_base::lanzamiento::entrada(root, &id, git).is_ok() {
            let out = on_terminal(root, &id, git, puerto);
            if retired_worktree(&out) {
                salida.reviewed += 1;
                revision.olvidar(&id);
            } else if let Some(mtime) = mtime {
                revision.anotar(&id, mtime, ahora);
            }
            if let Some(line) = memoria.informa(&id, &out) {
                salida.lines.push(line);
            }
            continue;
        }
        // Final receipt without a launch entry (a repair discarded the
        // receipt): the marker — else the receipt itself — names the
        // project, branch and session.
        let fuente = marker.as_ref().unwrap_or(receipt);
        let proyecto = {
            let p = text(fuente, "project");
            if p.is_empty() {
                project.to_path_buf()
            } else {
                PathBuf::from(p)
            }
        };
        // The session may stand in the marker or only in the receipt;
        // either source counts, absence in both is unknown (kept).
        let sesion = fuente.get("session").or_else(|| receipt.get("session"));
        let out = retire_orphan(
            git,
            &proyecto,
            &dir,
            text(fuente, "branch"),
            text(fuente, "base"),
            sesion,
            OrphanProof {
                receipt_final: true,
                launch_final: false,
                harness: fuente
                    .get("harness")
                    .or_else(|| receipt.get("harness"))
                    .and_then(Value::as_str),
                dev: fuente.get("dev").or_else(|| receipt.get("dev")),
                puerto,
            },
        );
        if retired_worktree(&out) {
            salida.reviewed += 1;
            revision.olvidar(&id);
        } else if let Some(mtime) = mtime {
            revision.anotar(&id, mtime, ahora);
        }
        if let Some(line) = memoria.informa(&id, &out) {
            salida.lines.push(line);
        }
    }
    memoria.guardar();
    revision.guardar();
    salida
}

/// One motor pass over final worktrees (the ticket's pass): terminal
/// receipts left unclosed first, then managed orphans — one shared cap
/// of worktree retirements (the first reported reason wins when both
/// halves see the same worktree).
pub fn prune_finals(
    root: &Path,
    project: &Path,
    git: &dyn Git,
    puerto: Option<&dyn crate::lanzador::encolar::Puerto>,
    ahora: f64,
    tope: usize,
) -> PruneOutcome {
    let mut salida = reconcile_terminal_con_tope(root, git, puerto, ahora, tope);
    let resto = tope.saturating_sub(salida.reviewed);
    let mas = sweep_orphans_con_tope(root, project, git, puerto, ahora, resto);
    salida.reviewed += mas.reviewed;
    for line in mas.lines {
        if !salida.lines.contains(&line) {
            salida.lines.push(line);
        }
    }
    salida
}

/// One build-cache directory the machine cap judges: a project's shared
/// cache or one worktree's declared build output. `protected` dirs (a
/// live dev's `target`) are counted but never removed.
pub struct CacheCandidate {
    /// Directory to measure (and, when unprotected, to trim).
    pub dir: PathBuf,
    /// A live dev owns this output: count it, never touch it.
    pub protected: bool,
}

/// LRU trim of build caches to `max_bytes` (PODA-PAREJA): oldest-active
/// unprotected directories go whole until the total fits; the newest
/// mtime anywhere in a tree is its last-use clock. Protected directories
/// stay even when the cap cannot be met, and that is reported. Returns
/// one line per removal, plus a kept line when still over the cap.
pub fn trim_build_caches(max_bytes: u64, candidates: Vec<CacheCandidate>) -> Vec<String> {
    let mut rows: Vec<(PathBuf, bool, u64, f64)> = Vec::new();
    for cand in candidates {
        let Ok(meta) = std::fs::symlink_metadata(&cand.dir) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let (bytes, newest) = dir_stats(&cand.dir);
        rows.push((cand.dir, cand.protected, bytes, newest));
    }
    let mut remaining: u64 = rows.iter().map(|r| r.2).sum();
    if remaining <= max_bytes {
        return Vec::new();
    }
    rows.sort_by(|a, b| a.3.total_cmp(&b.3).then_with(|| b.2.cmp(&a.2)));
    let mut lines = Vec::new();
    for (dir, protected, bytes, _) in &rows {
        if remaining <= max_bytes {
            break;
        }
        if *protected {
            continue;
        }
        match std::fs::remove_dir_all(dir) {
            Ok(()) => {
                remaining = remaining.saturating_sub(*bytes);
                lines.push(format!(
                    "cache-trim {}: freed {bytes} bytes (LRU, over cap)",
                    dir.display()
                ));
            }
            Err(e) => {
                lines.push(format!(
                    "cache-trim {}: kept (remove failed: {e})",
                    dir.display()
                ));
            }
        }
    }
    if remaining > max_bytes {
        lines.push(format!(
            "cache-trim: kept {remaining} bytes over cap {max_bytes} bytes: \
             protected dirs untouched, nothing else left to trim"
        ));
    }
    lines
}

/// Default age before an orphan build dir in temp goes, in hours.
pub const TMP_ORPHAN_H_DEFAULT: f64 = 6.0;

/// Machine threshold `[topes] tmp_huerfano_h` in the relay dir `casa`,
/// else [`TMP_ORPHAN_H_DEFAULT`]. Zero and garbage fall back to the
/// default: no threshold declared never means "sweep everything".
#[must_use]
pub fn tmp_orphan_h(casa: Option<&Path>) -> f64 {
    casa.and_then(|d| relay_config::tope_maquina_en(d, "tmp_huerfano_h"))
        .filter(|h| *h > 0.0)
        .unwrap_or(TMP_ORPHAN_H_DEFAULT)
}

/// Temp names the flow owns and the orphan sweep never touches: the gate's
/// `g-<pid>-*` trees (its own sweep retires the dead ones), `agent-relay-*`
/// flow files and the gate python scratch dirs.
fn is_flow_owned_tmp(name: &str) -> bool {
    name.starts_with("g-")
        || name.starts_with("agent-relay-")
        || name.starts_with("relay-py-unittest-")
}

/// Whether `dir` is a build dir: it, or one of its direct children, holds
/// the `CACHEDIR.TAG` marker cargo writes into every target dir (other
/// toolchains write it too, so the rule never matches on names).
fn is_build_dir(dir: &Path) -> bool {
    if dir.join("CACHEDIR.TAG").is_file() {
        return true;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries
        .flatten()
        .any(|e| e.path().join("CACHEDIR.TAG").is_file())
}

/// Mtime of `path` as epoch seconds; unreadable reads as zero (ancient:
/// the age guard alone never keeps, the holder and marker guards do).
fn mtime_of(path: &Path) -> f64 {
    std::fs::symlink_metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Newest mtime of `dir` and its direct children, as epoch seconds. The
/// clock is shallow on purpose: a fresh file deep inside a dead tree must
/// not rescue the tree, and a stale surface with churn underneath is not
/// what this sweep judges.
fn newest_shallow(dir: &Path) -> f64 {
    let mut newest = mtime_of(dir);
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            newest = newest.max(mtime_of(&entry.path()));
        }
    }
    newest
}

/// Whether a process holds `dir`: its cwd sits under it or it names the
/// dir as its live `CARGO_TARGET_DIR` (a build writing there right now).
/// The snapshot probe failing reads as held (fail closed). The open-files
/// probe (`pids_con_archivos_bajo`) answers `None` on every platform —
/// `sysinfo` has no open-file paths — and this caller proceeds without
/// that datum, on the cwd and environment probes alone.
fn tmp_dir_held(dir: &Path) -> bool {
    match live_pids_bajo(dir) {
        None => return true,
        Some(pids) if !pids.is_empty() => return true,
        _ => {}
    }
    match relay_core::proceso::pids_con_archivos_bajo(dir) {
        Some(pids) if !pids.is_empty() => return true,
        _ => {}
    }
    proceso_usa_cargo_target_dir(dir)
}

/// Orphan build-dir sweep over temp `roots` (TMP-HUERFANOS): a direct child
/// holding `CACHEDIR.TAG` (itself or a direct child of it) goes whole when
/// its newest shallow mtime is older than `threshold_hours` and no process
/// holds it. Flow-owned names, live request ids and anything outside the
/// roots' direct children are never touched. Returns one line per removal,
/// with path and size; a failed removal is reported, never silent.
#[must_use]
pub fn sweep_tmp_orphans(
    roots: &[PathBuf],
    live_ids: &std::collections::HashSet<String>,
    threshold_hours: f64,
    now: f64,
) -> Vec<String> {
    let mut lines = Vec::new();
    for root in roots {
        let canon_root = relay_core::fs::canonical(root).unwrap_or_else(|_| root.clone());
        let Ok(entries) = std::fs::read_dir(&canon_root) else {
            continue;
        };
        // KERNEL-50MB: walk the listing as a stream and look only at real
        // directories; a busy temp root holds tens of thousands of plain
        // files and none of them may be materialised on a pass.
        for child in entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
        {
            let Ok(meta) = std::fs::symlink_metadata(&child) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_dir() {
                continue;
            }
            // Never leave the root: the child must resolve to a direct
            // child of it, so a swapped symlink cannot smuggle a target in.
            let canon = relay_core::fs::canonical(&child).unwrap_or_else(|_| child.clone());
            if canon.parent() != Some(canon_root.as_path()) {
                continue;
            }
            let name = canon
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if is_flow_owned_tmp(&name) {
                continue;
            }
            if live_ids
                .iter()
                .any(|id| !id.is_empty() && name.contains(id))
            {
                continue;
            }
            if !is_build_dir(&canon) {
                continue;
            }
            if now - newest_shallow(&canon) < threshold_hours * 3600.0 {
                continue;
            }
            if tmp_dir_held(&canon) {
                continue;
            }
            let bytes = dir_stats(&canon).0;
            match std::fs::remove_dir_all(&canon) {
                Ok(()) => lines.push(format!(
                    "tmp-orphan {}: freed {bytes} bytes (older than {threshold_hours}h, no holder)",
                    canon.display()
                )),
                Err(e) => lines.push(format!(
                    "tmp-orphan {}: kept (remove failed: {e})",
                    canon.display()
                )),
            }
        }
    }
    lines
}

/// Live (non-terminal) request ids guarding temp names; `None` when a
/// receipt base is unreadable (fail closed: unknown liveness keeps all).
fn live_ids_of(projects: &[(PathBuf, PathBuf)]) -> Option<std::collections::HashSet<String>> {
    let mut live_ids = std::collections::HashSet::new();
    for (_, gestion) in projects {
        let root = relay_config::raiz_inbox(Path::new(gestion));
        let Ok(receipts) = relay_log::receipts_at_strict(&root) else {
            return None;
        };
        for (id, receipt) in &receipts {
            if !is_terminal(text(receipt, "status")) {
                live_ids.insert(id.clone());
            }
        }
    }
    Some(live_ids)
}

/// Daemon pass over the machine temp roots (TMP-HUERFANOS): the live
/// request ids of every registered project guard their names, and the
/// machine threshold guards the age. An unreadable receipt base stops the
/// whole pass: unknown liveness keeps everything (fail closed).
#[must_use]
pub fn prune_tmp_orphans(
    casa: &Path,
    projects: &[(PathBuf, PathBuf)],
    roots: &[PathBuf],
    now: f64,
) -> Vec<String> {
    let Some(live_ids) = live_ids_of(projects) else {
        return Vec::new();
    };
    sweep_tmp_orphans(roots, &live_ids, tmp_orphan_h(Some(casa)), now)
}

/// Disk relief before giving up (MAQUINA-DESPIERTA-DISCO): orphan gate
/// trees, orphan tmp build dirs and foreign skill-target profiles go, in
/// that order. Returns one line per action for the tick log. Only
/// relay-created paths go; owner checkouts, live trees and the `skill`
/// profile output stay.
#[must_use]
pub fn relieve_disk(
    casa: &Path,
    projects: &[(PathBuf, PathBuf)],
    skill: &Path,
    tmp_roots: &[PathBuf],
) -> Vec<String> {
    let mut lines = Vec::new();
    let git = relay_git::arbol::GitCli;
    for (repo, _) in projects {
        let (removed, freed) = relay_gate::tree::retire_orphans(Path::new(repo), &git, tmp_roots);
        if removed > 0 {
            lines.push(format!(
                "alivio-disco: árboles huérfanos de {}: retiró {removed}, liberó {:.1} MB",
                repo.display(),
                freed as f64 / 1_048_576.0
            ));
        }
    }
    if let Some(live_ids) = live_ids_of(projects) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        lines.extend(sweep_tmp_orphans(
            tmp_roots,
            &live_ids,
            tmp_orphan_h(Some(casa)),
            now,
        ));
    }
    let freed =
        relay_core::fs::trim_target_profile(&skill.join("target"), relay_core::fs::SKILL_PROFILE);
    if freed > 0 {
        lines.push(format!(
            "alivio-disco: target de la skill {}: recortado a {:.1} MB liberadas (perfil {})",
            skill.display(),
            freed as f64 / 1_048_576.0,
            relay_core::fs::SKILL_PROFILE
        ));
    }
    lines
}

/// Status of one request receipt, if it has one.
#[must_use]
pub fn receipt_status(receipts: &BTreeMap<String, Value>, id: &str) -> Option<String> {
    receipts
        .get(id)
        .and_then(|d| d.get("status"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Request id owning a worktree: the marker the launch wrote in its gitdir.
#[must_use]
pub fn request_of_worktree(dir: &Path) -> Option<String> {
    let marker = crate::delivery::marker(dir).ok()??;
    marker.get("id").and_then(Value::as_str).map(str::to_string)
}

#[cfg(test)]
mod signal_probes {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::{
        entrega_en_curso, recent_commit, recently_modified, trabajo_en_curso, trabajo_suelto_en_con,
    };
    use relay_git::arbol::FalsoGit;
    use std::path::Path;

    const PEDIDO: &str = "VIGIA-ESPERA-ENTREGA--PM-ejecutable--20261218154725-24074";
    const RELAY: &str = "/Users/mcalzadilla/.agents/skills/agent-relay/bin/relay";
    const INBOX: &str = "/Users/mcalzadilla/agent-relay-gestion/inbox";

    /// One row of a fixed process table.
    fn fila(pid: u32, ppid: u32, exe: &str, argv: &[&str]) -> relay_core::proceso::ProcesoInfo {
        relay_core::proceso::ProcesoInfo {
            pid,
            ppid,
            name: exe.rsplit('/').next().unwrap_or(exe).to_string(),
            exe: exe.into(),
            cmdline: argv.iter().map(|a| (*a).to_string()).collect(),
            cwd: std::path::PathBuf::new(),
            environ: Vec::new(),
            cpu_percent: 0.0,
            rss_bytes: 0,
            start_time: 0,
            zombie: false,
        }
    }

    /// The dev as its harness runs it: the prompt rides argv, and the prompt
    /// quotes the delivery command with the pedido id.
    fn dev(pid: u32) -> relay_core::proceso::ProcesoInfo {
        let prompt = format!(
            "TO: dev-VIGIA-ESPERA-ENTREGA ... al terminar corre {RELAY} dev_worktree \
             entregar {INBOX} --pedido {PEDIDO} --commit $(git rev-parse HEAD)"
        );
        fila(
            pid,
            1,
            "/Users/mcalzadilla/.cache/opencode/bin/opencode-real",
            &["opencode-real", "run", "--title", "dev", PEDIDO, &prompt],
        )
    }

    /// The delivery itself: the relay executable with its real argv.
    fn entrega(pid: u32, ppid: u32, id: &str) -> relay_core::proceso::ProcesoInfo {
        fila(
            pid,
            ppid,
            RELAY,
            &[
                RELAY,
                "dev_worktree",
                "entregar",
                INBOX,
                "--pedido",
                id,
                "--commit",
                "7ec17d5",
            ],
        )
    }

    #[test]
    fn a_dev_prompt_is_not_a_live_delivery() {
        // The harness argv quotes `entregar ... --pedido <id>`: the old
        // substring match held the watcher forever on this row alone.
        let tabla = vec![
            dev(100),
            fila(
                101,
                100,
                "/bin/zsh",
                &[
                    "/bin/zsh",
                    "-c",
                    "relay dev_worktree entregar --pedido",
                    PEDIDO,
                ],
            ),
        ];
        assert!(!entrega_en_curso(&tabla, PEDIDO, 100, 999));
        // Even without the watched tree, the exact argv never matches.
        assert!(!entrega_en_curso(&tabla, PEDIDO, 0, 999));
    }

    #[test]
    fn only_the_relay_entregar_of_the_exact_pedido_counts() {
        let otro = format!("{PEDIDO}-otro");
        let tabla = vec![
            entrega(200, 50, PEDIDO),
            // A longer id that merely starts with the same text.
            entrega(201, 50, &otro),
            // The same pedido in another subcommand.
            fila(
                202,
                50,
                RELAY,
                &[RELAY, "dev_worktree", "revisar", "--pedido", PEDIDO],
            ),
        ];
        assert!(entrega_en_curso(&tabla, PEDIDO, 0, 999));
        assert!(!entrega_en_curso(&tabla, "OTRO-PEDIDO", 0, 999));
        assert!(!entrega_en_curso(&tabla, "", 0, 999));
    }

    #[test]
    fn the_watched_tree_is_never_a_delivery() {
        // The watched pid and its descendants drop out: their argv is the
        // turn's own prompt, not a delivery it waits for.
        let tabla = vec![dev(100), entrega(200, 100, PEDIDO)];
        assert!(!entrega_en_curso(&tabla, PEDIDO, 100, 999));
        // Outside that tree the same delivery counts.
        assert!(entrega_en_curso(&tabla, PEDIDO, 0, 999));
    }

    /// VIGIA-SIN-FALSO-CAIDO: locks on the probes the sweep trusts. The
    /// rule-level tests double `recent_activity` away, so a regression
    /// making a probe always-false would bury live devs again uncaught —
    /// these pin the probe itself.
    fn git_con(ts: &str) -> FalsoGit {
        FalsoGit::default()
            .con("rev-parse --verify dev", Ok("abc"))
            .con("log -1 --format=%ct dev", Ok(ts))
    }

    #[test]
    fn recent_commit_reads_the_window() {
        let ahora = 1_700_000_000.0;
        let project = Path::new("/nonexistent-project");
        let dir = Path::new("/nonexistent-dir");
        // A commit a minute ago is a sign of life.
        assert!(recent_commit(
            &git_con("1699999940"),
            project,
            "dev",
            dir,
            1_800.0,
            ahora
        ));
        // A commit two hours ago is not.
        assert!(!recent_commit(
            &git_con("1699992800"),
            project,
            "dev",
            dir,
            1_800.0,
            ahora
        ));
    }

    #[test]
    fn recent_commit_fails_open() {
        let ahora = 1_700_000_000.0;
        let project = Path::new("/nonexistent-project");
        let dir = Path::new("/nonexistent-dir");
        // An unknown revision is no evidence: with nothing else answering,
        // there is no sign of life.
        let rota = FalsoGit::default().con("rev-parse --verify dev", Err("no repo"));
        assert!(!recent_commit(&rota, project, "dev", dir, 1_800.0, ahora));
        // An answered-but-unreadable repo reads as recent: a broken probe
        // never buries a live dev.
        let ilegible = FalsoGit::default()
            .con("rev-parse --verify dev", Ok("abc"))
            .con("log -1 --format=%ct dev", Ok("not-a-time"));
        assert!(recent_commit(
            &ilegible, project, "dev", dir, 1_800.0, ahora
        ));
        let sin_log = FalsoGit::default()
            .con("rev-parse --verify dev", Ok("abc"))
            .con("log -1 --format=%ct dev", Err("broken"));
        assert!(recent_commit(&sin_log, project, "dev", dir, 1_800.0, ahora));
    }

    /// The dev worktree: the watched CLI's cwd in the fixed table.
    const WT: &str = "/w/VIGIA-SEGUNDO-PLANO--PM-rust--20261219083835-2020";

    /// One row placed in a directory and born at an epoch second.
    fn en(
        mut p: relay_core::proceso::ProcesoInfo,
        cwd: &str,
        start_time: u64,
    ) -> relay_core::proceso::ProcesoInfo {
        p.cwd = cwd.into();
        p.start_time = start_time;
        p
    }

    #[test]
    fn a_live_process_of_the_dev_under_its_worktree_holds_the_vigia() {
        const DESDE: u64 = 950;
        let cli = en(dev(100), WT, 900);
        // The harness's own helper (an MCP server) was born with the session,
        // before the watcher: it lives under the worktree forever and must
        // not hold the cut.
        let mcp = en(
            fila(
                150,
                50,
                "/Users/mcalzadilla/.local/bin/mcview",
                &["mcview", "--mcp"],
            ),
            WT,
            900,
        );
        // The dev's own background work: a shell waiting on its build.
        let shell = en(
            fila(
                200,
                70,
                "/bin/zsh",
                &["/bin/zsh", "-c", "while kill -0 9; do sleep 5; done"],
            ),
            WT,
            1_000,
        );
        // Its build child sits deeper in the same worktree.
        let hijo = en(
            fila(201, 200, "/bin/cargo", &["cargo", "nextest"]),
            &format!("{WT}/target"),
            1_000,
        );
        assert!(trabajo_en_curso(
            &[cli.clone(), mcp.clone(), shell],
            100,
            999,
            DESDE,
            &|_| false
        ));
        assert!(trabajo_en_curso(
            &[cli.clone(), mcp.clone(), hijo],
            100,
            999,
            DESDE,
            &|_| false
        ));
        // A delivery is one more process of the turn: absorbed by the same
        // fact, no second condition.
        let entrega = en(entrega(300, 70, PEDIDO), WT, 1_000);
        assert!(trabajo_en_curso(
            &[cli.clone(), mcp.clone(), entrega],
            100,
            999,
            DESDE,
            &|_| false
        ));
        // Only the pre-existing helper: nothing of the dev is alive.
        assert!(!trabajo_en_curso(
            &[cli.clone(), mcp.clone()],
            100,
            999,
            DESDE,
            &|_| false
        ));
        // Born in the watcher's own second: not newer than the floor.
        let justo = en(fila(202, 70, "/bin/zsh", &["/bin/zsh"]), WT, DESDE);
        assert!(!trabajo_en_curso(
            &[cli.clone(), mcp.clone(), justo],
            100,
            999,
            DESDE,
            &|_| false
        ));
    }

    #[test]
    fn work_elsewhere_the_watched_tree_this_chain_and_zombies_never_hold() {
        const DESDE: u64 = 950;
        let cli = en(dev(100), WT, 900);
        let fuera_dir = en(fila(400, 70, "/bin/zsh", &["/bin/zsh"]), "/otro", 1_000);
        let arbol_propio = en(fila(101, 100, "/bin/zsh", &["/bin/zsh"]), WT, 1_000);
        let cadena = en(fila(999, 998, "/bin/relay", &["relay"]), WT, 1_000);
        let mut zombi = en(fila(401, 70, "/bin/zsh", &["/bin/zsh"]), WT, 1_000);
        zombi.zombie = true;
        let tabla = vec![cli, fuera_dir, arbol_propio, cadena, zombi];
        assert!(!trabajo_en_curso(&tabla, 100, 999, DESDE, &|_| false));
        // No watched row (or no cwd) is no worktree: never holds.
        let shell = en(fila(200, 70, "/bin/zsh", &["/bin/zsh"]), WT, 1_000);
        assert!(!trabajo_en_curso(
            std::slice::from_ref(&shell),
            100,
            999,
            DESDE,
            &|_| false
        ));
        assert!(!trabajo_en_curso(
            &[en(dev(100), "", 900), shell],
            100,
            999,
            DESDE,
            &|_| false
        ));
    }

    #[test]
    fn trabajo_suelto_keeps_only_the_devs_own_live_work() {
        const DESDE: u64 = 950;
        // The CLI already died: its row is gone, and the work it left runs on.
        let shell = en(
            fila(
                200,
                70,
                "/bin/zsh",
                &["/bin/zsh", "-c", "while kill -0 9; do sleep 5; done"],
            ),
            WT,
            1_000,
        );
        let hijo = en(
            fila(201, 200, "/bin/cargo", &["cargo", "nextest"]),
            &format!("{WT}/target"),
            1_000,
        );
        // Born before the watcher: a harness helper, not the dev's work.
        let viejo = en(fila(202, 70, "/bin/zsh", &["/bin/zsh"]), WT, 900);
        let fuera = en(fila(203, 70, "/bin/zsh", &["/bin/zsh"]), "/otro", 1_000);
        let mut zombi = en(fila(204, 70, "/bin/zsh", &["/bin/zsh"]), WT, 1_000);
        zombi.zombie = true;
        // The watcher's own chain never counts.
        let cadena = en(fila(998, 70, "/bin/relay", &["relay"]), WT, 1_000);
        let propia = en(
            fila(999, 998, "/bin/relay", &["relay", "lanzar", "vigia"]),
            WT,
            1_000,
        );
        let tabla = vec![shell.clone(), hijo, viejo, fuera, zombi, cadena, propia];
        assert_eq!(
            trabajo_suelto_en_con(&tabla, Path::new(WT), 999, DESDE, &|_| false),
            vec![
                (200, 1_000, shell.command_line()),
                (201, 1_000, "cargo nextest".to_string()),
            ]
        );
        // Nothing under the tree: nothing to resume.
        assert!(trabajo_suelto_en_con(&[], Path::new(WT), 999, DESDE, &|_| false).is_empty());
    }

    /// VIGIA-IGNORA-AUXILIARES: the caller's declared auxiliaries never
    /// resume a finished turn, but a process of the turn spawned inside
    /// one of them (a build in a terminal of the daemon) still counts.
    #[test]
    fn trabajo_suelto_ignora_auxiliares_declarados_pero_no_a_sus_hijos() {
        const DESDE: u64 = 950;
        let es_auxiliar = |p: &relay_core::proceso::ProcesoInfo| p.exe.ends_with("aux");
        let demonio = en(fila(300, 70, "/h/aux", &["aux", "daemon"]), WT, 1_000);
        let cargo_en_terminal = en(
            fila(301, 300, "/bin/cargo", &["cargo", "nextest"]),
            &format!("{WT}/target"),
            1_000,
        );
        let servicio = en(fila(302, 70, "/h/aux", &["aux", "serve"]), WT, 1_000);
        let cargo = en(
            fila(
                304,
                70,
                "/bin/cargo",
                &["cargo", "nextest", "run", "-p", "x"],
            ),
            WT,
            1_000,
        );
        let tabla = vec![demonio, cargo_en_terminal, servicio, cargo];
        assert_eq!(
            trabajo_suelto_en_con(&tabla, Path::new(WT), 999, DESDE, &es_auxiliar),
            vec![
                (301, 1_000, "cargo nextest".to_string()),
                (304, 1_000, "cargo nextest run -p x".to_string()),
            ]
        );
        // Only declared auxiliaries alive: nothing to resume for.
        let solos = vec![en(fila(300, 70, "/h/aux", &["aux", "daemon"]), WT, 1_000)];
        assert!(trabajo_suelto_en_con(&solos, Path::new(WT), 999, DESDE, &es_auxiliar).is_empty());
    }

    /// The same rule while the CLI is still alive: a declared auxiliary
    /// born after the watcher (the terminal daemon, an MCP server) does
    /// not hold the silence, but the dev's own `cargo` still does — and a
    /// `cargo` the daemon spawned counts too, exactly as after the CLI
    /// ended.
    #[test]
    fn trabajo_en_curso_ignora_auxiliares_pero_no_el_trabajo_del_dev() {
        const DESDE: u64 = 950;
        let es_auxiliar = |p: &relay_core::proceso::ProcesoInfo| p.exe.ends_with("aux");
        let cli = en(dev(100), WT, 900);
        let demonio = en(fila(300, 70, "/h/aux", &["aux", "daemon"]), WT, 1_000);
        let mcp = en(fila(302, 70, "/h/aux", &["aux", "--mcp"]), WT, 1_000);
        assert!(
            !trabajo_en_curso(
                &[cli.clone(), demonio.clone(), mcp],
                100,
                999,
                DESDE,
                &es_auxiliar
            ),
            "solo auxiliares vivos bajo el worktree: el turno cerrado no espera nada"
        );
        let cargo = en(
            fila(304, 70, "/bin/cargo", &["cargo", "nextest", "run"]),
            WT,
            1_000,
        );
        assert!(
            trabajo_en_curso(
                &[cli.clone(), demonio.clone(), cargo],
                100,
                999,
                DESDE,
                &es_auxiliar
            ),
            "un cargo del dev sí sostiene el silencio"
        );
        let cargo_en_terminal = en(
            fila(301, 300, "/bin/cargo", &["cargo", "nextest"]),
            &format!("{WT}/target"),
            1_000,
        );
        assert!(
            trabajo_en_curso(
                &[cli, demonio, cargo_en_terminal],
                100,
                999,
                DESDE,
                &es_auxiliar
            ),
            "el hijo de un auxiliar es trabajo del turno, como en trabajo_suelto_en_con"
        );
    }

    #[test]
    fn recently_modified_reads_the_mtime() {
        let temporal = tempfile::tempdir().unwrap();
        let dir = temporal.path();
        // Just-written work counts as activity.
        let ahora = relay_core::entorno::epoch_now();
        assert!(recently_modified(dir, 1_800.0, ahora));
        // A worktree untouched for an hour is quiet.
        let viejo = std::time::SystemTime::now() - std::time::Duration::from_secs(3_600);
        relay_core::fs::fijar_mtime(dir, viejo).unwrap();
        let ahora = relay_core::entorno::epoch_now();
        assert!(!recently_modified(dir, 1_800.0, ahora));
        // A missing worktree holds no activity.
        assert!(!recently_modified(
            Path::new("/nonexistent-wt"),
            1_800.0,
            ahora
        ));
    }
}
