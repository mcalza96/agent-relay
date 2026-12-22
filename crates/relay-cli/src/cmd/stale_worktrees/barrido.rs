use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use relay_git::worktree::{self, Verdict};
use relay_git::{Git, GitCli};

use super::cierre::sweep_close;
use super::lista::describe;

/// Scratch `GIT_INDEX_FILE` outside every worktree index.
pub(crate) fn scratch_index() -> Result<PathBuf, String> {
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
pub(crate) fn dirty(path: &Path) -> bool {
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
        let meta = relay_request::worktree_marca::metadata(&path)
            .ok()
            .flatten();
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
            let path_real = relay_core::fs::canonical(&path).unwrap_or_else(|_| path.clone());
            let still = worktree::list(&git, Path::new(repo))
                .unwrap_or_default()
                .iter()
                .any(|w| {
                    relay_core::fs::canonical(w).unwrap_or_else(|_| w.to_path_buf()) == path_real
                });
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
        relay_gate::tree::return_worktree_dependencies(
            Path::new(repo),
            &path,
            relay_engine_base::cupo::cupo_maquina(
                relay_core::entorno::agent_relay_dir().as_deref(),
                relay_engine_base::cupo::Tipo::Dev,
            ),
        );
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
