//! `relay recursos barrer <root> [--dry-run] [--json]`.
//!
//! One-time sweep: lists every worktree with its request state and frees
//! those whose request is terminal or has no receipt and no live process.
//! Same fail-closed rules as the transitions: a live session keeps the
//! worktree with the reason; an unpushed, unintegrated commit keeps only
//! the branch.
//! `--dry-run` frees nothing; the PO reviews its output before any real run.
#![forbid(unsafe_code)]

use crate::args::flag_present;
use relay_core::json::texto;
use relay_engine::recursos::{
    self, live_pids_under, on_pr_registered, plan_sweep, receipt_status, receipts_by_id,
    remove_temp_dirs, request_of_worktree, terminate_under, Candidate,
};
use relay_git::arbol::{Git, GitCli};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Inbox roots already known here: launches, receipts, queue and lines.
///
/// The launch log stays file-side; receipts come from the
/// table when it exists ([`relay_log::consultas::vivos`] plus one batch
/// read), from the files otherwise through `relay_log` (no traversal and no
/// SQL here). Queue-only (`.json`) projects without a base
/// come from [`relay_log::proyectos_cola`], the queue-side walk.
fn projects(root: &Path) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    let mut add = |v: &Value| {
        let p = v.get("project").and_then(Value::as_str).unwrap_or("");
        if !p.is_empty() && !seen.iter().any(|x| x == p) {
            seen.push(p.to_string());
        }
    };
    for e in relay_engine::proyeccion::recibos::leer_registro(root) {
        add(&e);
    }
    let db = root.join(".relay").join("eventos.db");
    if db.is_file() {
        if let Ok(base) = relay_log::conectar(&db) {
            if let Ok(vivos) = relay_log::consultas::vivos(&base) {
                let ids: Vec<relay_core::ids::PedidoId> = vivos
                    .iter()
                    .filter_map(|id| relay_core::ids::PedidoId::nuevo(id).ok())
                    .collect();
                if let Ok(lote) = relay_log::mostrar_recibos(Some(&base), root, &ids) {
                    for datos in lote.into_values().flatten() {
                        add(&datos);
                    }
                    return seen;
                }
            }
        }
    }
    for (_, ruta, v) in relay_log::receipts_with_path_at(root) {
        // Live files only: archived receipts never counted as projects.
        if ruta.parent().is_some_and(|p| p == root.join(".lanzar")) {
            add(&v);
        }
    }
    for proyecto in relay_log::proyectos_cola(root) {
        if !proyecto.is_empty() && !seen.iter().any(|x| x == &proyecto) {
            seen.push(proyecto);
        }
    }
    seen
}

/// Worktree directories of one project (`worktree list --porcelain`).
fn worktrees(git: &dyn Git, project: &Path) -> Vec<PathBuf> {
    let out = git
        .correr(project, &["worktree", "list", "--porcelain"])
        .unwrap_or_default();
    out.lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .map(PathBuf::from)
        .collect()
}

fn marker_of(dir: &Path) -> Option<Value> {
    relay_engine::delivery::marker(dir).ok()?
}

/// `true` unless proven pushed and integrated (fail closed). The launch
/// entry may be gone for old requests; the receipt carries the same fields.
fn unpushed(root: &Path, receipts: &std::collections::BTreeMap<String, Value>, id: &str) -> bool {
    let Some(receipt) = receipts.get(id) else {
        return true;
    };
    let entry = relay_engine::lanzamiento::entrada(root, id, &GitCli).ok();
    let field = |key: &str| {
        entry
            .as_ref()
            .and_then(|e| e.get(key))
            .or_else(|| receipt.get(key))
            .and_then(Value::as_str)
            .unwrap_or("")
    };
    let (project, branch) = (PathBuf::from(field("project")), field("branch"));
    let base = texto(receipt, "base");
    if branch.is_empty() || base.is_empty() || project.as_os_str().is_empty() {
        return true;
    }
    recursos::unpushed_unintegrated(&GitCli, &project, branch, base)
}

fn apply_free_all(root: &Path, dir: &Path, id: Option<&str>) -> (String, Option<String>) {
    if let Some(id) = id {
        // Automated sweep of a terminal receipt: no PM decision behind it,
        // so it is accounted as a flow leftover (RELANZAR-MOTIVO).
        match crate::dev_worktree_descartar::descartar(root, id, "bug-flujo", &GitCli) {
            Ok(_) => ("free-all".to_string(), None),
            Err(e) => ("keep".to_string(), Some(e)),
        }
    } else {
        free_by_marker(dir, false)
    }
}

/// Frees a worktree by its launch marker; `keep_branch` leaves the branch,
/// which carries commits no other ref holds.
fn free_by_marker(dir: &Path, keep_branch: bool) -> (String, Option<String>) {
    terminate_under(dir);
    if let Some(m) = marker_of(dir) {
        let project = PathBuf::from(texto(&m, "project"));
        on_pr_registered(&project, dir);
        if let Some(id) = m.get("id").and_then(Value::as_str) {
            remove_temp_dirs(id);
        }
        let branch = texto(&m, "branch").to_string();
        let dir_s = dir.to_string_lossy().to_string();
        let _ = GitCli.correr(&project, &["worktree", "unlock", &dir_s]);
        if GitCli
            .correr(&project, &["worktree", "remove", "--force", &dir_s])
            .is_err()
        {
            return (
                "keep".to_string(),
                Some("worktree remove refused".to_string()),
            );
        }
        if keep_branch {
            return (
                "free-worktree".to_string(),
                Some(recursos::BRANCH_KEPT.to_string()),
            );
        }
        if !branch.is_empty() {
            let reference = format!("refs/heads/{branch}");
            let tip = GitCli
                .correr(&project, &["rev-parse", &reference])
                .map(|t| t.trim().to_string())
                .unwrap_or_default();
            if !tip.is_empty() {
                // RETIRO-SIN-PERDER-COMMITS: a tip no remote holds is never
                // deleted. The worktree still goes; the branch stays.
                if !relay_git::punta_a_salvo(&GitCli, &project, &tip) {
                    eprintln!(
                        "no se borra {reference} (tip {tip}): el tip no está en origin/main ni en \
                         ninguna rama remota; se conserva la rama"
                    );
                    return (
                        "free-worktree".to_string(),
                        Some(recursos::BRANCH_KEPT.to_string()),
                    );
                }
                let _ = GitCli.correr(&project, &["update-ref", "-d", &reference, &tip]);
            }
        }
        ("free-all".to_string(), None)
    } else {
        (
            "keep".to_string(),
            Some("no marker, owner unknown".to_string()),
        )
    }
}

/// `args` start at `barrer`.
pub fn run(args: &[String]) -> i32 {
    if args.first().map(String::as_str) == Some("slot") {
        return slot(&args[1..]);
    }
    if args.first().map(String::as_str) != Some("barrer") {
        eprintln!("uso: relay recursos barrer <root> [--dry-run] [--json]");
        return 2;
    }
    let root = args.iter().enumerate().skip(1).find_map(|(i, a)| {
        (!a.starts_with("--") && args[i - 1] != "--dry-run" && args[i - 1] != "--json")
            .then(|| a.clone())
    });
    let Some(root) = root else {
        eprintln!("uso: relay recursos barrer <root> [--dry-run] [--json]");
        return 2;
    };
    let root = std::path::absolute(&root).unwrap_or_else(|_| PathBuf::from(&root));
    let dry = flag_present(args, "--dry-run");
    let as_json = flag_present(args, "--json");
    let receipts = receipts_by_id(&root);
    let mut cands: Vec<Candidate> = Vec::new();
    for project in projects(&root) {
        for dir in worktrees(&GitCli, Path::new(&project)) {
            if dir == Path::new(&project) {
                continue;
            }
            let request = request_of_worktree(&dir);
            let status = request
                .as_ref()
                .and_then(|id| receipt_status(&receipts, id));
            cands.push(Candidate {
                directory: dir,
                request,
                status,
            });
        }
    }
    cands.sort_by(|a, b| a.directory.cmp(&b.directory));
    let rows = plan_sweep(cands, &|d| !live_pids_under(d).is_empty(), &|id| {
        unpushed(&root, &receipts, id)
    });
    let mut out = Vec::new();
    for r in &rows {
        let (action, reason) = if dry || r.action == "keep" {
            (r.action.clone(), r.reason.clone())
        } else {
            match r.action.as_str() {
                "free-processes" => {
                    let pids = terminate_under(&r.directory);
                    (format!("freed-processes({})", pids.len()), None)
                }
                "free-build-dirs" => (r.action.clone(), r.reason.clone()),
                "free-worktree" => free_by_marker(&r.directory, true),
                _ => apply_free_all(
                    &root,
                    &r.directory,
                    r.request.as_deref().filter(|id| {
                        receipts
                            .get(*id)
                            .and_then(|d| d.get("status"))
                            .and_then(Value::as_str)
                            .is_some_and(|s| s != "closed")
                    }),
                ),
            }
        };
        out.push(json!({
            "directory": r.directory.to_string_lossy(),
            "request": r.request,
            "state": r.state,
            "action": if dry && action != "keep" { format!("would-{}", action) } else { action },
            "reason": reason,
        }));
    }
    if as_json {
        println!("{}", Value::Array(out));
    } else {
        for v in &out {
            println!(
                "{:<14} {:<60} {:<10} {}",
                v["action"].as_str().unwrap_or(""),
                v["directory"].as_str().unwrap_or(""),
                v["request"].as_str().unwrap_or("-"),
                v["state"].as_str().unwrap_or(""),
            );
        }
    }
    0
}

/// `relay recursos slot <prefijos> -- <programa> [args…]`:
/// the shim's entry. A heavy call takes a machine slot, runs the program and
/// keeps the slot until it exits; anything else runs straight through.
fn slot(args: &[String]) -> i32 {
    use relay_gate::ranuras;
    let Some(sep) = args.iter().position(|a| a == "--") else {
        eprintln!("uso: relay recursos slot <prefijos> -- <programa> [args…]");
        return 2;
    };
    let prefijos: Vec<String> = args
        .first()
        .filter(|_| sep >= 1)
        .map(|p| p.split('|').map(str::to_string).collect())
        .unwrap_or_default();
    let Some((programa, resto)) = args[sep + 1..].split_first() else {
        eprintln!("uso: relay recursos slot <prefijos> -- <programa> [args…]");
        return 2;
    };
    let ya = std::env::var_os(ranuras::HELD_ENV).is_some();
    let maquina = relay_core::entorno::agent_relay_dir().unwrap_or_default();
    let _ranura = if !ya && ranuras::es_pesado(&prefijos, resto) {
        let limite = ranuras::limite_maquina(&maquina);
        let dir = ranuras::dir_ranuras(&maquina);
        let inicio = std::time::Instant::now();
        let mut espero = false;
        let mut aviso = |n: usize| {
            espero = true;
            eprintln!("relay: esperando una ranura pesada ({n}/{n} ocupadas en la máquina)");
        };
        match ranuras::take_slot(
            &dir,
            limite,
            std::time::Duration::from_millis(500),
            &mut aviso,
        ) {
            Ok(r) => {
                if espero {
                    // Machine-readable wait: the gate log carries it and the
                    // gate sums every such line into its row.
                    eprintln!(
                        "{}{:.1} s",
                        relay_core::entorno::SLOT_WAIT_PREFIX,
                        inicio.elapsed().as_secs_f64()
                    );
                }
                Some(r)
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                // The launcher died while waiting: abandon instead of running
                // the heavy command without it (SKILL-INSTALA-SIN-COLA).
                eprintln!("relay: sin lanzador; se abandona la espera de ranura");
                return 1;
            }
            Err(e) => {
                eprintln!("relay: sin ranura ({e}); corre sin esperar");
                None
            }
        }
    } else {
        None
    };
    let mut comando = std::process::Command::new(programa);
    comando.args(resto);
    if _ranura.is_some() {
        comando.env(ranuras::HELD_ENV, "1");
    }
    match comando.status() {
        Ok(estado) => estado.code().unwrap_or(1),
        Err(e) => {
            eprintln!("relay recursos slot: {programa}: {e}");
            127
        }
    }
}
