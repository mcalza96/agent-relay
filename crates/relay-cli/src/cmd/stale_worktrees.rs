//! Stale worktree sweep (native `stale_worktrees`, PY-CUT-SWEEP-R2).
//!
//! Ports `scripts/sweep/stale_worktrees.py` whole: listing every worktree
//! left behind by a finished request, and reaping the stale ones with
//! `--reap`. Decisions reuse [`relay_git::worktree`] (`classify`,
//! `Verdict::decide`, `conserve`, `remove`, `prune`); execution reuses the
//! native `dev_worktree` actions (`cerrar`, `descartar`, `retirar_dir`).
//! The terminal-order check reuses the native order-life reader
//! (`vida_lecturas::atender_estado`) with a fail-keep session fallback.

use relay_git::worktree::{self, Class, Verdict};
use relay_git::{Git, GitCli};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Short ref the sweep compares against (`core/main.py REMOTO`).
const REMOTE: &str = "origin/main";
/// Default `--base` (`core/main.py NOMBRE`).
const BASE: &str = "main";
/// Default `--older-than` hours, reused by the wake pass.
const OLDER_HOURS: f64 = 24.0;
/// Final receipts: a terminal order with no launch entry still ends here.
const FINAL_STATES: &[&str] = &["closed", "discarded", "superseded", "dropped"];

/// Command line: `stale_worktrees [repo] [--base B] [--reap]
/// [--older-than H] [--pg-root DIR] [--dry-run] [--solo-postgres]`.
struct Args {
    repo: String,
    base: String,
    reap: bool,
    older: f64,
    pg_root: Option<String>,
    dry: bool,
    solo_postgres: bool,
}

fn usage() -> i32 {
    eprintln!(
        "usage: relay stale_worktrees [repo] [--base B] [--reap] \
         [--older-than H] [--pg-root DIR] [--dry-run] [--solo-postgres]"
    );
    2
}

fn parse(args: &[String]) -> Option<Args> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "List the git worktrees a finished request left behind, or reap them.\n\
             \n\
             usage: relay stale_worktrees [repo] [--base B] [--reap] \
             [--older-than H] [--pg-root DIR] [--dry-run] [--solo-postgres]\n\
             \n\
             --solo-postgres stops idle agent postgres under --pg-root without\n\
             touching worktrees (no repo needed): the adapter-shim entry point."
        );
        std::process::exit(0);
    }
    let mut rest = Vec::new();
    let mut older: Option<f64> = None;
    let mut pg_root: Option<String> = None;
    let mut reap = false;
    let mut dry = false;
    let mut solo_postgres = false;
    let mut base = BASE.to_string();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--reap" => reap = true,
            "--dry-run" => dry = true,
            "--solo-postgres" => solo_postgres = true,
            "--base" => {
                i += 1;
                base = args.get(i)?.clone();
            }
            "--older-than" => {
                i += 1;
                older = Some(args.get(i)?.parse().ok()?);
            }
            "--pg-root" => {
                i += 1;
                pg_root = Some(args.get(i)?.clone());
            }
            a if a.starts_with('-') => return None,
            a => rest.push(a.to_string()),
        }
        i += 1;
    }
    if rest.len() > 1 {
        return None;
    }
    Some(Args {
        repo: rest.first().cloned().unwrap_or_else(|| ".".to_string()),
        base,
        reap,
        older: older.unwrap_or(OLDER_HOURS),
        pg_root,
        dry,
        solo_postgres,
    })
}

/// Directories some process has as its cwd (`lsof -a -d cwd -Fn`).
fn in_use() -> BTreeSet<PathBuf> {
    let out = Command::new("lsof")
        .args(["-a", "-d", "cwd", "-Fn"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    out.lines()
        .filter_map(|l| l.strip_prefix('n'))
        .map(PathBuf::from)
        .collect()
}

fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// One-line state of a worktree, same spelling as the Python list mode.
fn describe(class: &Class, base: &str) -> String {
    match class {
        Class::Removable => "REMOVABLE".to_string(),
        Class::Dirty => "DIRTY".to_string(),
        Class::Ahead(n) => format!("AHEAD    ({n} commits outside {base})"),
        Class::InUse => "IN USE".to_string(),
        Class::Missing => "MISSING  (run `git worktree prune`)".to_string(),
    }
}

/// `<gestion>/inbox` maps to `<gestion>`; any other root maps to itself.
pub(crate) fn gestion_of(root: &Path) -> PathBuf {
    let abs = real(root);
    if abs.file_name().is_some_and(|n| n == "inbox") {
        abs.parent().map(Path::to_path_buf).unwrap_or(abs)
    } else {
        abs
    }
}

/// Launch-log entries (`<gestion>/inbox/.lanzar/log`, one JSON object per
/// line; a broken line is skipped, like the Python reader).
pub(crate) fn launch_records(root: &Path) -> Vec<serde_json::Value> {
    let path = gestion_of(root).join("inbox/.lanzar/log");
    std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l.trim()).ok())
        .filter(serde_json::Value::is_object)
        .collect()
}

/// Receipts by order id (`root/.lanzar/*.delivery`, live or archived).
pub(crate) fn receipts(root: &Path) -> BTreeMap<String, serde_json::Value> {
    relay_engine::resuelto_io::recibos_de(root)
        .into_iter()
        .collect()
}

/// Ids whose `.delivery` exists but does not parse.
fn illegible(root: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for dir in [root.join(".lanzar"), root.join(".lanzar/archivo")] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("delivery") {
                continue;
            }
            let ok = std::fs::read_to_string(&path)
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .is_some();
            if !ok {
                out.insert(
                    path.file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or_default()
                        .to_string(),
                );
            }
        }
    }
    out
}

fn text(value: Option<&serde_json::Value>) -> &str {
    value.and_then(serde_json::Value::as_str).unwrap_or("")
}

/// Whether the order session shows busy in the opencode store.
///
/// `None` on an unreadable store: unknown, never a removal reason.
pub(crate) fn session_busy(session: &str) -> Option<bool> {
    let db = std::env::var("OPENCODE_DB").unwrap_or_else(|_| {
        let home = std::env::var("HOME").unwrap_or_default();
        format!("{home}/.local/share/opencode/opencode.db")
    });
    let conn = rusqlite::Connection::open_with_flags(
        Path::new(&db),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    conn.query_row(
        "select time_busy, time_idle from session_v2 where id = ?1",
        [session],
        |row| {
            let busy: i64 = row.get(0).unwrap_or(0);
            let idle: i64 = row.get(1).unwrap_or(0);
            Ok(busy > idle)
        },
    )
    .ok()
}

/// Terminality of a launch entry, mirroring `records.estado_pedido`.
///
/// The native order-life reader decides; only the harness branch stays
/// with the caller, resolved here by the opencode store with the same
/// fail-closed rule (an unobservable session keeps the worktree).
fn order_terminal(
    root: &Path,
    entry: &serde_json::Value,
    receipt: Option<&serde_json::Value>,
) -> bool {
    let payload = serde_json::json!({
        "root": root.to_string_lossy(),
        "entry": entry,
        "recibo": receipt.cloned().unwrap_or(serde_json::Value::Null),
    });
    let Ok(answer) = relay_engine::vida_lecturas::atender_estado(&payload) else {
        return false;
    };
    if answer
        .get("desconocido")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        return false;
    }
    if !answer
        .get("harness")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        // Same split as `records.vivo`: only a live order keeps the worktree.
        return !matches!(text(answer.get("estado")), "lanzado" | "en_gate");
    }
    let session = text(entry.get("session"));
    if session.is_empty() {
        return true;
    }
    // Unreadable store means unknown, and unknown keeps the worktree.
    match session_busy(session) {
        Some(running) => !running,
        None => false,
    }
}

/// Whether a launch entry counts as live for the skill notice audience,
/// mirroring `vivo_para(estado_pedido(...), cupo=False)`.
///
/// Same reader as [`order_terminal`] with the opposite unknown polarity:
/// an unobservable order is no activity (the notice only goes to whoever
/// holds something live), while the sweep keeps the worktree.
pub(crate) fn order_alive(
    root: &Path,
    entry: &serde_json::Value,
    receipt: Option<&serde_json::Value>,
) -> bool {
    let payload = serde_json::json!({
        "root": root.to_string_lossy(),
        "entry": entry,
        "recibo": receipt.cloned().unwrap_or(serde_json::Value::Null),
    });
    let Ok(answer) = relay_engine::vida_lecturas::atender_estado(&payload) else {
        return false;
    };
    if answer
        .get("desconocido")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        return false;
    }
    if !answer
        .get("harness")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        return matches!(text(answer.get("estado")), "lanzado" | "en_gate");
    }
    let session = text(entry.get("session"));
    if session.is_empty() {
        return false;
    }
    session_busy(session).is_some_and(|running| running)
}

/// Scratch `GIT_INDEX_FILE` outside every worktree index.
fn scratch_index() -> Result<PathBuf, String> {
    let mut path = std::env::temp_dir();
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    path.push(format!("stale-index-{unique}-{}", std::process::id()));
    std::fs::write(&path, "").map_err(|e| e.to_string())?;
    Ok(path)
}

/// Uncommitted state for the save, ignoring the build output like Python.
fn dirty(path: &Path) -> bool {
    GitCli
        .correr(
            path,
            &[
                "--no-optional-locks",
                "status",
                "--porcelain",
                "--untracked-files=all",
                ":!target/",
            ],
        )
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
}

/// Sweep line for a dev worktree: the engine decides, `dev_worktree` acts.
///
/// Returns `None` when the plain classify/age path below must run instead
/// (terminal order without a receipt, a discard/remove still too young, or
/// a dry discard/remove): the Python fall-through, kept so a dry run still
/// shows `would remove`.
#[allow(clippy::too_many_arguments)]
fn sweep_close(
    repo: &str,
    meta: &serde_json::Value,
    path: &Path,
    dry: bool,
    busy: &BTreeSet<PathBuf>,
    older: f64,
    now: f64,
) -> Option<String> {
    let id = text(meta.get("id"));
    let root = meta
        .get("gestion")
        .and_then(serde_json::Value::as_str)
        .filter(|g| !g.is_empty())
        .map(|g| Path::new(g).join("inbox"))
        .unwrap_or_default();
    let data: BTreeMap<String, serde_json::Value> = if root.as_os_str().is_empty() {
        BTreeMap::new()
    } else {
        receipts(&root)
    };
    let receipt = data.get(id);
    let entry = if root.as_os_str().is_empty() {
        None
    } else {
        launch_records(&root)
            .into_iter()
            .find(|e| text(e.get("id")) == id)
    };
    let mut terminal = match &entry {
        Some(e) => order_terminal(&root, e, receipt),
        None => false,
    };
    if receipt.is_none() && !root.as_os_str().is_empty() && !illegible(&root).contains(id) {
        if terminal {
            return None;
        }
        return Some(format!(
            "kept {}: entrega aislada pendiente de cierre verificado",
            path.display()
        ));
    }
    let estado = receipt
        .and_then(|r| r.get("status"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("sin_recibo");
    let commit = text(receipt.and_then(|r| r.get("commit")));
    if entry.is_none() && FINAL_STATES.contains(&relay_log::consultas::normalizar(estado)) {
        terminal = true;
    }
    let real_path = real(path);
    if busy.iter().any(|d| {
        let r = real(d);
        r == real_path || r.starts_with(real_path.join(""))
    }) {
        return Some(format!("kept {}: in use", path.display()));
    }
    let integrated = !commit.is_empty()
        && estado == "delivered"
        && terminal
        && GitCli
            .correr(
                Path::new(repo),
                &["merge-base", "--is-ancestor", commit, REMOTE],
            )
            .is_ok();
    // Same table as the `worktree.barrido` engine op: close an integrated
    // delivery, discard a superseded one, remove a closed throwaway.
    let action = if !terminal {
        "keep"
    } else if estado == "delivered" && integrated {
        "close"
    } else if estado == "superseded" {
        "discard"
    } else if matches!(estado, "closed" | "descartado" | "dropped") {
        "remove"
    } else {
        "keep"
    };
    if dry && action != "keep" {
        return Some(format!(
            "would {action} {}: {estado} receipt",
            path.display()
        ));
    }
    if action == "close" {
        return match crate::dev_worktree_cerrar::cerrar(&root, id, commit, false) {
            Ok(_) => Some(format!(
                "closed {}: delivered worktree integrated in origin/main",
                path.display()
            )),
            Err(e) => Some(format!("kept {}: closure pending: {e}", path.display())),
        };
    }
    let retire = action == "discard" || action == "remove" || (estado == "sin_entrega" && terminal);
    if !retire {
        return Some(format!(
            "kept {}: entrega {estado} sin integrar",
            path.display()
        ));
    }
    if (now - worktree::last_activity(&GitCli, path)) / 3600.0 < older {
        return None;
    }
    let saved = if dirty(path) {
        match scratch_index().and_then(|index| {
            worktree::conserve(&GitCli, Path::new(repo), path, &index).map_err(|e| e.to_string())
        }) {
            Ok(c) => format!(" saved as {} {}", c.branch, c.short),
            Err(e) => return Some(format!("FAILED {}: {e}", path.display())),
        }
    } else {
        String::new()
    };
    if action == "discard" && receipt.is_some_and(|r| r.get("commit").is_some()) {
        return match crate::dev_worktree_descartar::descartar(&root, id, "superseded", &GitCli) {
            Ok(_) => Some(format!(
                "discarded {}: superseded delivery{saved}",
                path.display()
            )),
            Err(e) => Some(format!("kept {}: closure pending: {e}", path.display())),
        };
    }
    match crate::dev_worktree_retirar_ticket::retirar_dir(&root, path, &GitCli) {
        Ok(_) => {
            let kind = if saved.is_empty() {
                "removable"
            } else {
                "dirty"
            };
            Some(format!(
                "removed {} ({kind}){saved}; rama y candado retirados",
                path.display()
            ))
        }
        Err(e) => Some(format!("kept {}: closure pending: {e}", path.display())),
    }
}

/// Reap pass over every non-main worktree plus idle agent postgres.
fn reap(
    repo: &str,
    base: &str,
    busy: &BTreeSet<PathBuf>,
    older: f64,
    now: f64,
    dry: bool,
) -> Vec<String> {
    let git = GitCli;
    let mut done = Vec::new();
    let listed = worktree::list(&git, Path::new(repo)).unwrap_or_default();
    for path in listed {
        let meta = relay_request::lineas_sync::metadata(&path).ok().flatten();
        let had_meta = meta.is_some();
        if let Some(meta) = meta {
            if let Some(line) = sweep_close(repo, &meta, &path, dry, busy, older, now) {
                done.push(line);
                continue;
            }
        }
        let active = if path.is_dir() {
            worktree::last_activity(&git, &path)
        } else {
            0.0
        };
        let class = match worktree::classify(&git, Path::new(repo), base, &path, &[]) {
            Ok(c) => c,
            Err(e) => {
                done.push(format!("FAILED {}: {e}", path.display()));
                continue;
            }
        };
        let first = describe(&class, base)
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_string();
        if first == "IN" {
            done.push(format!("kept {}: in use", path.display()));
            continue;
        }
        if first == "MISSING" {
            if !dry {
                let _ = git.correr(
                    Path::new(repo),
                    &["worktree", "unlock", &path.to_string_lossy()],
                );
                let _ = git.correr(Path::new(repo), &["worktree", "prune"]);
            }
            let still = worktree::list(&git, Path::new(repo))
                .unwrap_or_default()
                .iter()
                .any(|w| real(w) == real(&path));
            done.push(if still {
                format!(
                    "FAILED {}: sigue registrado tras unlock/prune",
                    path.display()
                )
            } else {
                format!("pruned {}", path.display())
            });
            continue;
        }
        let hours = (now - active) / 3600.0;
        let verdict = Verdict::decide("cerrado", true, false, &class, hours, older);
        let retire = matches!(verdict, Verdict::Retire { .. });
        let conserve = matches!(verdict, Verdict::Retire { conserve: true });
        if !retire {
            done.push(format!(
                "kept {}: {}, git activity {:.0} h ago",
                path.display(),
                class.tag(),
                hours
            ));
            continue;
        }
        let mut saved = String::new();
        if conserve {
            if dry {
                saved = format!(
                    " saved as conserva/wt-{}",
                    path.file_name().and_then(|n| n.to_str()).unwrap_or("?")
                );
            } else {
                match scratch_index().and_then(|index| {
                    worktree::conserve(&git, Path::new(repo), &path, &index)
                        .map_err(|e| e.to_string())
                }) {
                    Ok(c) => saved = format!(" saved as {} {}", c.branch, c.short),
                    Err(e) => {
                        done.push(format!("FAILED {}: {e}", path.display()));
                        continue;
                    }
                }
            }
        }
        if had_meta && !dry && worktree::locked(&git, Path::new(repo), &path).unwrap_or(false) {
            if let Err(e) = git.correr(
                Path::new(repo),
                &["worktree", "unlock", &path.to_string_lossy()],
            ) {
                done.push(format!("FAILED {}: {e}", path.display()));
                continue;
            }
        }
        if dry {
            done.push(format!(
                "would remove {} ({}){saved}",
                path.display(),
                class.tag()
            ));
            continue;
        }
        if let Err(e) = git.correr(
            Path::new(repo),
            &["worktree", "remove", "--force", &path.to_string_lossy()],
        ) {
            done.push(format!("FAILED {}: {e}", path.display()));
            continue;
        }
        done.push(format!(
            "removed {} ({}){saved}",
            path.display(),
            class.tag()
        ));
    }
    if !dry {
        worktree::prune(&git, Path::new(repo));
    }
    done
}

/// `(pid, ppid, command)` rows of the process table.
fn processes() -> Vec<(u32, u32, String)> {
    let out = Command::new("ps")
        .args(["-axo", "pid=,ppid=,command="])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    out.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let pid: u32 = parts.next()?.parse().ok()?;
            let ppid: u32 = parts.next()?.parse().ok()?;
            Some((pid, ppid, parts.collect::<Vec<_>>().join(" ")))
        })
        .collect()
}

/// `(pg_ctl, datadir)` of every postmaster under `pg_root` with no client
/// and no recent WAL write. No root, no postgres to stop.
fn idle_postgres(pg_root: Option<&str>, older: f64, now: f64) -> Vec<(String, String)> {
    let Some(root) = pg_root.filter(|r| !r.is_empty()) else {
        return Vec::new();
    };
    let procs = processes();
    let prefix = format!(
        "{}{}",
        real(Path::new(root)).display(),
        std::path::MAIN_SEPARATOR
    );
    let mut found = Vec::new();
    for (pid, _, cmd) in &procs {
        let words: Vec<&str> = cmd.split_whitespace().collect();
        let [bin, rest @ ..] = words.as_slice() else {
            continue;
        };
        if Path::new(bin).file_name().and_then(|n| n.to_str()) != Some("postgres") {
            continue;
        }
        let Some(at) = rest.iter().position(|w| *w == "-D") else {
            continue;
        };
        let Some(datadir) = rest.get(at + 1) else {
            continue;
        };
        if !real(Path::new(datadir))
            .display()
            .to_string()
            .starts_with(&prefix)
        {
            continue;
        }
        let clients = procs.iter().any(|(_, ppid, c)| {
            ppid == pid
                && c.starts_with("postgres: ")
                && (c.contains('(') && c.contains(')') || c.contains("[local]"))
        });
        let written = std::fs::read_dir(Path::new(datadir).join("pg_wal"))
            .map(|rd| {
                rd.flatten()
                    .filter_map(|e| e.metadata().ok())
                    .filter_map(|m| m.modified().ok())
                    .filter_map(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs_f64())
                    .fold(0.0, f64::max)
            })
            .unwrap_or(0.0);
        if !clients && (now - written) / 3600.0 >= older {
            let ctl = Path::new(bin)
                .parent()
                .map(|p| p.join("pg_ctl"))
                .unwrap_or_else(|| PathBuf::from("pg_ctl"));
            found.push((ctl.to_string_lossy().into_owned(), (*datadir).to_string()));
        }
    }
    found
}

fn stop_postgres(pg_root: Option<&str>, older: f64, dry: bool, now: f64) -> Vec<String> {
    idle_postgres(pg_root, older, now)
        .into_iter()
        .map(|(ctl, datadir)| {
            if dry {
                return format!("would stop postgres {datadir}");
            }
            let ok = Command::new(&ctl)
                .args(["-D", &datadir, "stop", "-m", "fast", "-w", "-t", "60"])
                .output()
                .is_ok_and(|o| o.status.success());
            if ok {
                format!("stopped postgres {datadir}")
            } else {
                format!("FAILED to stop postgres {datadir}")
            }
        })
        .collect()
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// List mode: one line per worktree; exit 1 when something is removable.
fn list_mode(repo: &str, base: &str, busy: &BTreeSet<PathBuf>) -> i32 {
    let git = GitCli;
    let busy_list: Vec<PathBuf> = busy.iter().cloned().collect();
    let mut removable = 0;
    for path in worktree::list(&git, Path::new(repo)).unwrap_or_default() {
        let class = worktree::classify(&git, Path::new(repo), base, &path, &busy_list)
            .unwrap_or(Class::Missing);
        if class == Class::Removable {
            removable += 1;
        }
        println!("{:<10} {}", describe(&class, base), path.display());
    }
    if removable > 0 {
        println!("{removable} removable: git -C {repo} worktree remove <path> (branches stay)");
        1
    } else {
        0
    }
}

pub fn run(args: &[String]) -> i32 {
    let Some(opts) = parse(args) else {
        return usage();
    };
    if opts.solo_postgres {
        let now = now_secs();
        let lines = stop_postgres(opts.pg_root.as_deref(), opts.older, opts.dry, now);
        if lines.iter().all(|l| l.trim().is_empty()) {
            println!("nothing to reap");
        } else {
            println!("{}", lines.join("\n"));
        }
        return 0;
    }
    if GitCli
        .correr(
            Path::new(&opts.repo),
            &["rev-parse", "--verify", "-q", &opts.base],
        )
        .map(|s| s.trim().is_empty())
        .unwrap_or(true)
    {
        eprintln!(
            "error: {} is not a git repo with a branch {:?}",
            opts.repo, opts.base
        );
        return 2;
    }
    if opts.reap {
        let now = now_secs();
        let mut lines = reap(&opts.repo, &opts.base, &in_use(), opts.older, now, opts.dry);
        lines.extend(stop_postgres(
            opts.pg_root.as_deref(),
            opts.older,
            opts.dry,
            now,
        ));
        if lines.iter().all(|l| l.trim().is_empty()) {
            println!("nothing to reap");
        } else {
            println!("{}", lines.join("\n"));
        }
        return 0;
    }
    list_mode(&opts.repo, &opts.base, &in_use())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_list_defaults() {
        let opts = parse(&[]).expect("empty args parse");
        assert_eq!(opts.repo, ".");
        assert_eq!(opts.base, "main");
        assert!(!opts.reap && !opts.dry && !opts.solo_postgres);
        assert_eq!(opts.older, OLDER_HOURS);
        assert!(opts.pg_root.is_none());
    }

    #[test]
    fn parses_reap_flags() {
        let opts = parse(
            &[
                "/repo",
                "--base",
                "main",
                "--reap",
                "--older-than",
                "48",
                "--dry-run",
            ]
            .iter()
            .map(|s| (*s).to_string())
            .collect::<Vec<_>>(),
        )
        .expect("reap args parse");
        assert_eq!(opts.repo, "/repo");
        assert!(opts.reap && opts.dry);
        assert_eq!(opts.older, 48.0);
    }

    #[test]
    fn rejects_unknown_flags() {
        assert!(parse(&["--reap-all".to_string()]).is_none());
        assert!(parse(&["a".to_string(), "b".to_string()]).is_none());
    }

    #[test]
    fn parses_solo_postgres() {
        let opts = parse(
            &[
                "--solo-postgres",
                "--pg-root",
                "/tmp/pg",
                "--older-than",
                "48",
            ]
            .iter()
            .map(|s| (*s).to_string())
            .collect::<Vec<_>>(),
        )
        .expect("solo-postgres args parse");
        assert!(opts.solo_postgres);
        assert!(!opts.reap);
        assert_eq!(opts.pg_root.as_deref(), Some("/tmp/pg"));
        assert_eq!(opts.older, 48.0);
    }

    #[test]
    fn idle_postgres_needs_a_root() {
        assert!(idle_postgres(None, 24.0, now_secs()).is_empty());
        assert!(idle_postgres(Some(""), 24.0, now_secs()).is_empty());
    }

    #[test]
    fn describe_spelling_matches_python() {
        assert_eq!(describe(&Class::Removable, "main"), "REMOVABLE");
        assert_eq!(describe(&Class::Dirty, "main"), "DIRTY");
        assert_eq!(
            describe(&Class::Ahead(3), "main"),
            "AHEAD    (3 commits outside main)"
        );
        assert_eq!(describe(&Class::InUse, "main"), "IN USE");
        assert!(describe(&Class::Missing, "main").starts_with("MISSING"));
    }

    #[test]
    fn terminal_orders_end() {
        assert!(FINAL_STATES.contains(&"closed"));
        assert!(!FINAL_STATES.contains(&"delivered"));
    }
}
