//! Close pass of the stale sweep (PY-CUT-SWEEP-R3, tope 400/archivo):
//! lectores de terminalidad mas el pase que cierra/descarta/remueve.

use relay_git::worktree::{self, Verdict};
use relay_git::{Git, GitCli};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::stale_worktrees::{describe, launch_records, receipts, FINAL_STATES, REMOTE};
use crate::stale_worktrees_orden::{illegible, order_terminal, text};

/// Canonicalize, falling back to the raw path.
pub(crate) fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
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
/// `None` falls through to the plain classify/age path below (dry runs show
/// `would remove` like the Python fall-through did).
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
pub(crate) fn reap(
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
