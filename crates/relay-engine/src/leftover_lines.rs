//! Leftover lines the background job does not collect (RUST-53A1).
//!
//! Ports `restos_de_lineas` from `scripts/sweep/sweep.py`: orphan `pm/*`
//! branches, active lines without own commits that stayed quiet past
//! [`ABANDONED_DAYS`] awake days, and half-written records (no branch and
//! no worktree). Only what needs a human decision: an integrated line is
//! closed elsewhere. Each item carries a stable key, so the caller warns
//! once per fact although the text changes («5 days ago»).

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use relay_core::reloj::{minutos_despiertos, FuenteReposo};
use relay_git::Git;
use serde_json::{json, Value};

use crate::proyeccion::lineas::linea_activa;
use crate::proyeccion::recibos::{leer_registro, recibos_con_ruta};
use crate::proyeccion::Diffs;

/// Awake days without activity after which an active line is abandoned.
pub const ABANDONED_DAYS: f64 = 3.0;

/// Receipt states that keep a request alive (`records.VIVOS`).
const LIVE: &[&str] = &["lanzado", "en_gate"];

/// One leftover: the notice text and its stable dedup key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    pub text: String,
    pub key: String,
}

/// What one pass reads besides the files under `root`.
pub struct Pass<'a> {
    /// Mailbox root (`<gestion>/inbox`).
    pub root: &'a Path,
    /// Project of the pass.
    pub repo: &'a str,
    /// Tickets with a dev running now (from the harness).
    pub running: &'a BTreeSet<String>,
    /// Path of `dev_worktree` quoted in the commands of the notice.
    pub dev_worktree: &'a str,
    /// Now, epoch seconds.
    pub now: f64,
    /// Sleep intervals, discounted from the quiet time.
    pub sleep: &'a dyn FuenteReposo,
}

fn is_repo(candidate: &str) -> Option<String> {
    if candidate.is_empty() {
        return None;
    }
    let real = std::fs::canonicalize(candidate).ok()?;
    real.join(".git")
        .exists()
        .then(|| real.to_string_lossy().into_owned())
}

fn text(data: &Value, key: &str) -> String {
    data.get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// `.lineas/*.json` with a `linea`, by name (the later path wins).
fn line_records(root: &Path) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    let Ok(dir) = std::fs::read_dir(root.join(".lineas")) else {
        return out;
    };
    let mut paths: Vec<PathBuf> = dir
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    paths.sort();
    for path in paths {
        let Some(data) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .filter(Value::is_object)
        else {
            continue;
        };
        let name = text(&data, "linea");
        if !name.is_empty() {
            out.insert(name, data);
        }
    }
    out
}

/// Projects with lines to watch: the pass's repo plus the mailbox's.
fn projects(root: &Path, repo: &str, records: &BTreeMap<String, Value>) -> Vec<String> {
    let mut out = BTreeSet::new();
    out.extend(is_repo(repo));
    for entry in leer_registro(root) {
        out.extend(is_repo(&text(&entry, "project")));
    }
    for data in records.values() {
        out.extend(is_repo(&text(data, "project")));
    }
    out.into_iter().collect()
}

/// A dev running or a receipt in `lanzado`/`en_gate`: not discardable.
pub fn line_has_live_request(root: &Path, name: &str, running: &BTreeSet<String>) -> bool {
    let log = leer_registro(root);
    let by_id: BTreeMap<String, String> = log
        .iter()
        .map(|e| (text(e, "id"), text(e, "linea")))
        .collect();
    for (id, _, data) in recibos_con_ruta(root) {
        let line = Some(text(&data, "linea"))
            .filter(|l| !l.is_empty())
            .or_else(|| by_id.get(&id).cloned())
            .unwrap_or_default();
        if LIVE.contains(&relay_log::consultas::normalizar(
            text(&data, "status").as_str(),
        )) && line == name
        {
            return true;
        }
    }
    log.iter()
        .any(|e| text(e, "linea") == name && running.contains(&text(e, "ticket")))
}

fn git_out(git: &dyn Git, project: &str, args: &[&str]) -> Option<String> {
    git.correr(Path::new(project), args).ok()
}

/// Own subjects of the branch over main (first parent, no syncs).
fn own_commits(git: &dyn Git, project: &str, branch: &str, main: &str) -> bool {
    let range = format!("{main}..{branch}");
    git_out(
        git,
        project,
        &["log", "--first-parent", "--format=%s", &range],
    )
    .is_some_and(|log| {
        log.lines()
            .any(|s| !s.is_empty() && !s.starts_with("Sincroniza "))
    })
}

/// Awake days since the line's last activity (branch tip or record).
fn quiet_days(git: &dyn Git, pass: &Pass, name: &str, project: &str, branch: &str) -> Option<f64> {
    let mut moments = Vec::new();
    if let Some(tip) = git_out(git, project, &["log", "-1", "--format=%ct", branch]) {
        moments.extend(
            tip.lines()
                .next()
                .and_then(|l| l.trim().parse::<f64>().ok()),
        );
    }
    let record = pass.root.join(".lineas").join(format!("{name}.json"));
    if let Ok(modified) = std::fs::metadata(record).and_then(|m| m.modified()) {
        if let Ok(d) = modified.duration_since(std::time::UNIX_EPOCH) {
            moments.push(d.as_secs_f64());
        }
    }
    let last = moments.into_iter().reduce(f64::max)?;
    Some(minutos_despiertos(last, pass.now, pass.sleep) / 1440.0)
}

fn orphan(branch: &str, project: &str) -> Leftover {
    Leftover {
        text: format!(
            "rama huerfana {branch} en {project} (sin registro de linea): \
             retirala con `git -C {project} branch -D {branch}` \
             (si esta en un worktree, retiralo primero: `git -C {project} worktree list`)"
        ),
        key: format!("rama:{branch}"),
    }
}

/// Every leftover of the pass, in the order the Python listed them.
pub fn leftovers<D: Diffs>(pass: &Pass, git: &dyn Git, diffs: &D) -> Vec<Leftover> {
    let records = line_records(pass.root);
    let by_branch: BTreeMap<String, String> = records
        .iter()
        .filter(|(_, d)| !text(d, "branch").is_empty())
        .map(|(n, d)| (text(d, "branch"), n.clone()))
        .collect();
    let active = |d: &Value| {
        let base = d.get("base").and_then(Value::as_str);
        linea_activa(&text(d, "project"), &text(d, "branch"), base, diffs)
    };
    let root = pass.root.display();
    let tool = pass.dev_worktree;
    let mut out = Vec::new();
    for project in projects(pass.root, pass.repo, &records) {
        let Some(list) = git_out(
            git,
            &project,
            &["branch", "--list", "--format=%(refname:short)", "pm/*"],
        ) else {
            continue;
        };
        let alive: BTreeSet<String> = list
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect();
        let main = git_out(
            git,
            &project,
            &["rev-parse", "--verify", "refs/remotes/origin/main^{commit}"],
        )
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
        for branch in &alive {
            let Some(name) = by_branch.get(branch) else {
                out.push(orphan(branch, &project));
                continue;
            };
            let data = &records[name];
            if main.is_empty()
                || !active(data)
                || own_commits(git, &project, branch, &main)
                || line_has_live_request(pass.root, name, pass.running)
            {
                continue;
            }
            match quiet_days(git, pass, name, &project, branch) {
                Some(days) if days > ABANDONED_DAYS => out.push(Leftover {
                    text: format!(
                        "linea {name} (activa) sin commits propios sobre main desde hace \
                         {days:.0} dias: descartala con `python3 {tool} linea descartar \
                         {root} --linea {name} --motivo \"linea quieta sin commits propios\"`"
                    ),
                    key: format!("linea:{name}"),
                }),
                _ => {}
            }
        }
        for (name, data) in &records {
            if !active(data) || alive.contains(&text(data, "branch")) {
                continue;
            }
            let declared = text(data, "project");
            let same = declared == project
                || std::fs::canonicalize(&declared).is_ok_and(|p| p.to_string_lossy() == project);
            let directory = text(data, "directory");
            if !same || (!directory.is_empty() && Path::new(&directory).is_dir()) {
                continue;
            }
            out.push(Leftover {
                text: format!(
                    "linea {name} (activa) sin rama ni worktree: el registro quedo a medias; \
                     complétalo con `python3 {tool} linea descartar {root} --linea {name} \
                     --motivo \"registro sin rama ni worktree\"`"
                ),
                key: format!("linea:{name}"),
            });
        }
    }
    out
}

/// Bridge op `sweep.leftover_lines`.
///
/// Payload: `{root, repo, running_tickets, dev_worktree, now, sleep}`;
/// answer: `{leftovers: [{text, key}]}`.
pub fn op_leftover_lines(payload: &Value) -> Result<Value, String> {
    let need = |k: &str| {
        payload.get(k).and_then(Value::as_str).ok_or(format!(
            "sweep.leftover_lines: payload needs {{\"{k}\": ...}}"
        ))
    };
    let root = PathBuf::from(need("root")?);
    let repo = need("repo")?;
    let dev_worktree = need("dev_worktree")?;
    let now = payload
        .get("now")
        .and_then(Value::as_f64)
        .ok_or("sweep.leftover_lines: payload needs {\"now\": EPOCH}")?;
    let running: BTreeSet<String> = payload
        .get("running_tickets")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let sleep: Vec<(f64, f64)> = payload
        .get("sleep")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| Some((p.get(0)?.as_f64()?, p.get(1)?.as_f64()?)))
                .collect()
        })
        .unwrap_or_default();
    let pass = Pass {
        root: &root,
        repo,
        running: &running,
        dev_worktree,
        now,
        sleep: &sleep,
    };
    let items = leftovers(&pass, &relay_git::GitCli, &crate::proyeccion::CliDiffs);
    Ok(
        json!({"leftovers": items.iter().map(|l| json!({"text": l.text, "key": l.key})).collect::<Vec<_>>()}),
    )
}
