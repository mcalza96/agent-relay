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
use std::process::Command;
use std::time::Duration;

use relay_git::arbol::Git;
use serde_json::{json, Value};

/// Why a terminal request's branch outlives its worktree.
pub const BRANCH_KEPT: &str = "branch kept: unpushed, unintegrated commit";

/// Receipts whose request is over: the worktree may go.
pub const TERMINAL: [&str; 4] = ["superseded", "descartado", "dropped", "closed"];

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

/// Removes the declared build dirs inside `worktree`, returning the ones
/// actually removed. Absolute entries and `..` escapes are skipped: the
/// declaration may only name output inside the worktree. Tracked files are
/// never touched: only the listed directories go.
pub fn remove_build_dirs(worktree: &Path, dirs: &[String]) -> Vec<String> {
    let mut removed = Vec::new();
    for dir in dirs {
        let rel = Path::new(dir);
        if rel.is_absolute()
            || rel
                .components()
                .any(|c| c == std::path::Component::ParentDir)
        {
            continue;
        }
        let target = worktree.join(rel);
        if target.is_dir() && std::fs::remove_dir_all(&target).is_ok() {
            removed.push(dir.clone());
        }
    }
    removed
}

/// Bytes under `dir`, ignoring errors and never following symlinks (a
/// linked `target` pointing outside the worktree must never count outside
/// bytes, nor be removed below).
fn dir_bytes(dir: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    for entry in rd.flatten() {
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        } else if meta.is_dir() {
            total = total.saturating_add(dir_bytes(&entry.path()));
        } else {
            total = total.saturating_add(meta.len());
        }
    }
    total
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

/// Temp dirs of one request: entries under `$TMPDIR` carrying the request
/// id in the name.
#[must_use]
pub fn temp_dirs_for(id: &str) -> Vec<PathBuf> {
    let tmp = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".to_string());
    temp_dirs_in(Path::new(&tmp), id)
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

/// Shortest rendering of a GB figure (`18.5`, not `18.500000`), like the
/// Python `f"{n:g}"`.
fn short(n: f64) -> String {
    if n == n.trunc() {
        format!("{}", n as u64)
    } else {
        format!("{n}")
    }
}

/// The disk refusal names the resource: `low disk: X GB free < Y GB`.
#[must_use]
pub fn low_disk_line(free_gb: f64, min_gb: f64) -> String {
    format!(
        "low disk: {} GB free < {} GB",
        short(free_gb),
        short(min_gb)
    )
}

/// Is a session alive? A numeric session is a pid, probed with a zero
/// signal; a named harness session (`ses_…`) cannot be probed here, so it
/// counts as alive (fail closed). No session is not alive.
#[must_use]
pub fn session_alive(session: Option<&Value>) -> bool {
    crate::reacciones::sesion_viva(session, |pid| {
        nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_ok()
    })
}

/// Does the branch hold commits neither pushed nor integrated? The tip past
/// `base` and outside `origin/main` means unpushed work; any git failure
/// reads as unpushed (fail closed).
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
    match crate::cierre_main::ancestro(git, project, &tip, "origin/main") {
        Ok(true) => false,
        Ok(false) => true,
        Err(_) => true,
    }
}

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Pids of this process and its ancestors: never signalled.
fn own_chain() -> Vec<u32> {
    let mut chain = vec![std::process::id()];
    while let Some(ppid) = run(
        "ps",
        &["-o", "ppid=", "-p", &chain[chain.len() - 1].to_string()],
    )
    .and_then(|s| s.trim().parse::<u32>().ok())
    .filter(|p| *p > 1 && !chain.contains(p))
    {
        chain.push(ppid);
    }
    chain
}

/// Pids with their cwd under `dir`.
#[must_use]
pub fn live_pids_under(dir: &Path) -> Vec<u32> {
    let top = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let chain = own_chain();
    let mut pid = 0u32;
    let mut rows: Vec<(u32, PathBuf)> = Vec::new();
    for line in run("lsof", relay_avisos::limpieza::LSOF_CWD)
        .unwrap_or_default()
        .lines()
    {
        match (line.strip_prefix('p'), line.strip_prefix('n')) {
            (Some(id), _) => pid = id.parse().unwrap_or(0),
            (_, Some(cwd)) if pid != 0 && !chain.contains(&pid) => {
                let path = PathBuf::from(cwd);
                if path.starts_with(&top) {
                    rows.push((pid, path));
                }
            }
            _ => {}
        }
    }
    let mut pids: Vec<u32> = rows.into_iter().map(|(p, _)| p).collect();
    pids.sort_unstable();
    pids.dedup();
    pids
}

fn signal(pid: u32, kill: bool) {
    let flag = if kill { "-KILL" } else { "-TERM" };
    let _ = Command::new("kill").args([flag, &pid.to_string()]).output();
}

/// Ends processes with their cwd under `dir` (SIGTERM, short grace, then
/// SIGKILL survivors) and returns the signalled pids. Best-effort: listing
/// or signalling failures never fail the caller.
pub fn terminate_under(dir: &Path) -> Vec<u32> {
    let mut pids = live_pids_under(dir);
    if pids.is_empty() {
        return Vec::new();
    }
    for pid in &pids {
        signal(*pid, false);
    }
    std::thread::sleep(Duration::from_millis(250));
    let alive = live_pids_under(dir);
    pids.retain(|p| alive.contains(p));
    for pid in &pids {
        signal(*pid, true);
    }
    pids
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn receipt_of(root: &Path, id: &str) -> Option<Value> {
    let pid = relay_core::ids::PedidoId::nuevo(id).ok()?;
    let ruta = relay_request::recibo_escritor::ruta_recibo(root, &pid);
    std::fs::read_to_string(&ruta)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
}

/// The launch entry and receipt of one request, if both still match.
fn entry_and_receipt(root: &Path, id: &str, git: &dyn Git) -> Option<(Value, Value)> {
    let entry = crate::lanzamiento::entrada(root, id, git).ok()?;
    let receipt = receipt_of(root, id)?;
    Some((entry, receipt))
}

/// `delivered` effect: the dev's processes go once the session is idle;
/// the worktree stays (criterion 1). Never fails: the receipt is already
/// written, the effect is best-effort.
pub fn on_delivered(root: &Path, id: &str, git: &dyn Git) -> Value {
    let Some((entry, _)) = entry_and_receipt(root, id, git) else {
        return json!({"freed": [], "kept": "no launch entry"});
    };
    if session_alive(entry.get("session")) {
        return json!({"freed": [], "kept": "live session in the worktree"});
    }
    let dir = PathBuf::from(text(&entry, "directory"));
    let pids = terminate_under(&dir);
    json!({"freed": ["processes"], "pids": pids, "kept": Value::Null})
}

/// Frees the declared build output of one worktree (criterion 2: PR
/// registered; tracked files intact). Never fails the registration.
pub fn on_pr_registered(project: &Path, directory: &Path) -> Vec<String> {
    let dirs = relay_config::leer(project)
        .map(|c| build_dirs(&c))
        .unwrap_or_default();
    remove_build_dirs(directory, &dirs)
}

/// `superseded` effect: worktree, branch, temp dirs and processes go
/// (criterion 3). Fail closed: a live session keeps the worktree with the
/// reason; an unpushed, unintegrated commit keeps only the branch. Kept
/// worktrees still lose their declared `build_dirs` first, best-effort.
pub fn on_superseded(root: &Path, id: &str, git: &dyn Git) -> Value {
    let Some((entry, receipt)) = entry_and_receipt(root, id, git) else {
        return json!({"freed": [], "kept": "no launch entry"});
    };
    let project = PathBuf::from(text(&entry, "project"));
    let dir = PathBuf::from(text(&entry, "directory"));
    if session_alive(entry.get("session")) {
        // A live session keeps the worktree, but build output is regenerable:
        // it goes first, best-effort, and never fails the transition.
        let build = on_pr_registered(&project, &dir);
        let mut freed = Vec::new();
        if !build.is_empty() {
            freed.push("build_dirs");
        }
        return json!({"freed": freed, "kept": "live session in the worktree"});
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
    terminate_under(&dir);
    let build = on_pr_registered(&project, &dir);
    if !build.is_empty() {
        freed.push("build_dirs");
    }
    let temp = remove_temp_dirs(id);
    if !temp.is_empty() {
        freed.push("temp_dirs");
    }
    let reference = format!("refs/heads/{branch}");
    let tip = git
        .correr(&project, &["rev-parse", &reference])
        .map(|t| t.trim().to_string())
        .unwrap_or_default();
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
    let dir_s = dir.to_string_lossy().to_string();
    let _ = git.correr(&project, &["worktree", "unlock", &dir_s]);
    if git
        .correr(&project, &["worktree", "remove", "--force", &dir_s])
        .is_err()
    {
        return json!({"freed": freed, "kept": "worktree remove refused"});
    }
    freed.push("worktree");
    if keep_branch {
        return json!({"freed": freed, "kept": BRANCH_KEPT});
    }
    if !tip.is_empty()
        && git
            .correr(&project, &["update-ref", "-d", &reference, &tip])
            .is_ok()
    {
        freed.push("branch");
    }
    json!({"freed": freed, "kept": Value::Null})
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
        let row = if TERMINAL.contains(&state.as_str()) {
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

/// Bridge op `recursos.delivered`: `{root, id}` → `{freed, kept[, pids]}`.
pub fn op_delivered(payload: &Value) -> Result<Value, String> {
    let root = payload.get("root").and_then(Value::as_str).unwrap_or("");
    let id = payload.get("id").and_then(Value::as_str).unwrap_or("");
    if root.is_empty() || id.is_empty() {
        return Err("recursos.delivered: falta root o id".to_string());
    }
    Ok(on_delivered(Path::new(root), id, &relay_git::arbol::GitCli))
}

/// Bridge op `recursos.superseded`: `{root, id}` → `{freed, kept}`.
pub fn op_superseded(payload: &Value) -> Result<Value, String> {
    let root = payload.get("root").and_then(Value::as_str).unwrap_or("");
    let id = payload.get("id").and_then(Value::as_str).unwrap_or("");
    if root.is_empty() || id.is_empty() {
        return Err("recursos.superseded: falta root o id".to_string());
    }
    Ok(on_superseded(
        Path::new(root),
        id,
        &relay_git::arbol::GitCli,
    ))
}

/// Terminal receipts whose worktree outlived its transition effect.
///
/// The effect runs on the transition, but fails closed while the dev's
/// session is still alive (a relaunch supersedes a running dev) or a
/// `worktree remove` is refused; nothing retried it, so those worktrees
/// stayed forever. The motor calls this on each drain pass: only receipts
/// in [`TERMINAL`] whose `directory` still exists get the same terminal
/// effect again, under the same guards. Returns one line per request that
/// freed something.
pub fn reconcile_terminal(root: &Path, git: &dyn Git) -> Vec<String> {
    let mut lines = Vec::new();
    for (id, receipt) in receipts_by_id(root) {
        if !TERMINAL.contains(&text(&receipt, "status")) {
            continue;
        }
        let dir = text(&receipt, "directory");
        if dir.is_empty() || !Path::new(dir).is_dir() {
            continue;
        }
        let out = on_superseded(root, &id, git);
        let freed = out.get("freed").and_then(Value::as_array);
        if freed.is_some_and(|f| !f.is_empty()) {
            lines.push(format!("recursos {id}: freed {}", out["freed"]));
        }
    }
    lines
}

/// Receipts by request id for the sweep.
#[must_use]
pub fn receipts_by_id(root: &Path) -> BTreeMap<String, Value> {
    relay_request::recibos::leer_recibos(root)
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
