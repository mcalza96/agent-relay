//! RUST-53B maintenance: quota per project, log rotation with a cap and
//! terminal-worktree reap over fixture repos.
//!
//! Deleted Python tests and their replacements here:
//!
//! `test_barrido_maquina.py` maps to `cuota_*` (same budget, floor and
//! leftover-flow numbers the Python run printed before deletion).
//!
//! `test_log_fondo_rota.py` maps to `rotacion_*` (append-fd rotation,
//! below-cap no-op, dead logs moved exactly once).
//!
//! `test_worktrees_terminales.py` maps to `worktrees_*` (discarded worktree
//! retired, uncommitted work conserved as a branch, delivered kept).
//!
//! `test_dev_inactivo.py` (the `avisar_terminados` cases) is native in
//! `relay_avisos` terminados; the rest of `sweep/watch.py` is characterized
//! in `watch_sweep` (PY-RESIDUO-SWEEP).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_engine::mantencion::{attention_marks, order_by_attention, quota_for, share};
use relay_engine::rotar::{self, DEAD_LOGS, DEAD_MARK, DEFAULT_CAP, LIVE_LOG};
use relay_git::worktree::{self, Class, Verdict};
use relay_git::{Git, GitCli};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn sh(repo: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@local")
        .env("GIT_COMMITTER_NAME", "fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@local")
        .env("GIT_AUTHOR_DATE", "2020-01-01T00:00:00+00:00")
        .env("GIT_COMMITTER_DATE", "2020-01-01T00:00:00+00:00")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Fixture repo with one commit on main; returns its path inside `base`.
fn repo(base: &Path, nombre: &str) -> PathBuf {
    let repo = base.join(nombre);
    std::fs::create_dir_all(&repo).unwrap();
    sh(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("base.txt"), "base\n").unwrap();
    sh(&repo, &["add", "-A"]);
    sh(&repo, &["commit", "-qm", "base"]);
    repo
}

/// Age a worktree past the reap gate: backdate HEAD, index and reflog.
fn age(path: &Path, hours: f64) {
    let git = GitCli;
    let dir = git
        .correr(path, &["rev-parse", "--absolute-git-dir"])
        .unwrap();
    let old =
        std::time::SystemTime::now() - std::time::Duration::from_secs((hours * 3600.0) as u64);
    for f in ["HEAD", "index", "logs/HEAD"] {
        let p = Path::new(&dir).join(f);
        if p.exists() {
            let _ = std::fs::File::options()
                .write(true)
                .open(&p)
                .and_then(|f| f.set_modified(old));
        }
    }
}

// --- quota: Replacement: test_barrido_maquina.py -> cuota_* ---

#[test]
fn cuota_un_proyecto_recibe_el_presupuesto_completo() {
    assert_eq!(quota_for(300.0, 1, 60.0), 300.0);
    let repos = vec!["/r/a".to_string()];
    assert_eq!(
        share(300.0, 60.0, &repos, &HashMap::new()),
        vec![("/r/a".to_string(), 300.0)]
    );
}

#[test]
fn cuota_reparto_conservador_y_flujo_de_lo_no_usado() {
    let repos = ["/r/a", "/r/b", "/r/c"].map(str::to_string).to_vec();
    assert_eq!(
        share(300.0, 60.0, &repos, &HashMap::new()),
        repos.iter().map(|r| (r.clone(), 100.0)).collect::<Vec<_>>()
    );
    let mut usado = HashMap::new();
    usado.insert("/r/a".to_string(), 10.0);
    assert_eq!(
        share(300.0, 60.0, &repos, &usado),
        vec![
            ("/r/a".to_string(), 100.0),
            ("/r/b".to_string(), 145.0),
            ("/r/c".to_string(), 145.0),
        ]
    );
    // Parity pin with the Python run before deletion:
    // `{'/r/a': 100.0, '/r/b': 145.0, '/r/c': 145.0}`.
}

#[test]
fn cuota_piso_y_casos_borde() {
    assert_eq!(quota_for(30.0, 2, 60.0), 60.0);
    assert_eq!(quota_for(0.0, 3, 60.0), 0.0);
    assert_eq!(quota_for(300.0, 0, 60.0), 0.0);
}

#[test]
fn cuota_orden_sin_inanicion_y_marcas_alternadas() {
    let entradas = vec![("b".to_string(), 2000.0), ("a".to_string(), 1000.0)];
    assert_eq!(
        order_by_attention(&entradas),
        vec!["a".to_string(), "b".to_string()]
    );
    // Marks are touched in reverse pass order with rising instants: whoever
    // ran last carries the oldest mark and starts the next pass.
    let marcas = attention_marks(&["a".to_string(), "b".to_string()], 3000.0);
    assert_eq!(
        marcas,
        vec![("b".to_string(), 3000.0), ("a".to_string(), 3001.0)]
    );
    let segunda = order_by_attention(&marcas);
    assert_eq!(segunda, vec!["b".to_string(), "a".to_string()]);
}

// --- rotation: Replacement: test_log_fondo_rota.py -> rotacion_* ---

fn casa() -> tempfile::TempDir {
    tempfile::TempDir::new().unwrap()
}

#[test]
fn rotacion_con_descriptor_abierto_en_append() {
    let tmp = casa();
    let logs = tmp.path().join("Library").join("Logs");
    std::fs::create_dir_all(&logs).unwrap();
    let vivo = logs.join(LIVE_LOG);
    let previo = "linea anterior\n".repeat((DEFAULT_CAP as usize) / 15 + 1);
    assert!((previo.len() as u64) > DEFAULT_CAP);
    std::fs::write(&vivo, previo.as_bytes()).unwrap();
    let copia = logs.join(format!("{LIVE_LOG}.1"));
    {
        use std::io::Write;
        let mut viejo = std::fs::OpenOptions::new()
            .append(true)
            .open(&vivo)
            .unwrap();
        assert!(rotar::rotate(&vivo, DEFAULT_CAP).unwrap());
        assert_eq!(std::fs::read(&copia).unwrap(), previo.as_bytes());
        viejo.write_all(b"escritura tardia\n").unwrap();
        viejo.flush().unwrap();
    }
    assert_eq!(std::fs::read(&vivo).unwrap(), b"escritura tardia\n");
    assert_eq!(std::fs::read(&copia).unwrap(), previo.as_bytes());
    assert!(!logs.join(format!("{LIVE_LOG}.2")).exists());
}

#[test]
fn rotacion_bajo_el_tope_no_toca_nada() {
    let tmp = casa();
    let logs = tmp.path().join("Library").join("Logs");
    std::fs::create_dir_all(&logs).unwrap();
    let vivo = logs.join(LIVE_LOG);
    std::fs::write(&vivo, b"corto\n").unwrap();
    assert!(!rotar::rotate(&vivo, DEFAULT_CAP).unwrap());
    assert!(!logs.join(format!("{LIVE_LOG}.1")).exists());
    assert_eq!(std::fs::read(&vivo).unwrap(), b"corto\n");
}

#[test]
fn rotacion_muertos_se_mueven_una_sola_vez() {
    let tmp = casa();
    let logs = tmp.path().join("Library").join("Logs");
    let sesiones = tmp.path().join("ges").join(".sesiones");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::create_dir_all(&sesiones).unwrap();
    for (raiz, nombre) in [
        (&logs, DEAD_LOGS[2]),
        (&sesiones, DEAD_LOGS[0]),
        (&sesiones, DEAD_LOGS[1]),
    ] {
        std::fs::write(raiz.join(nombre), format!("contenido de {nombre}")).unwrap();
    }
    let raices = [logs.as_path(), sesiones.as_path()];
    let lineas = rotar::move_dead(&raices, DEAD_MARK);
    assert_eq!(lineas.len(), 2, "{lineas:?}");
    for (raiz, nombre) in [
        (&logs, DEAD_LOGS[2]),
        (&sesiones, DEAD_LOGS[0]),
        (&sesiones, DEAD_LOGS[1]),
    ] {
        assert!(!raiz.join(nombre).exists());
        assert_eq!(
            std::fs::read_to_string(raiz.join("archivo").join(nombre)).unwrap(),
            format!("contenido de {nombre}")
        );
    }
    // One-time move: a reappeared name is not moved again.
    std::fs::write(sesiones.join(DEAD_LOGS[0]), "resucitado").unwrap();
    rotar::move_dead(&raices, DEAD_MARK);
    assert!(sesiones.join(DEAD_LOGS[0]).exists());
}

// --- worktrees: Replacement: test_worktrees_terminales.py -> worktrees_* ---

fn worktree(repo: &Path, base: &Path, pid: &str, branch: &str) -> PathBuf {
    let path = base.join(format!("wt-{pid}"));
    sh(
        repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            branch,
            path.to_str().unwrap(),
            "main",
        ],
    );
    path
}

#[test]
fn worktrees_descartado_se_retira_y_entregado_se_conserva() {
    let tmp = casa();
    let git = GitCli;
    let repo = repo(tmp.path(), "repo");

    // Case 1: superseded, clean and old -> removed, branch gone.
    let wt = worktree(&repo, tmp.path(), "sup-1", "dev/SUP-1");
    age(&wt, 48.0);
    let clase = worktree::classify(&git, &repo, "main", &wt, &[]).unwrap();
    assert_eq!(clase, Class::Removable);
    let horas = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
        - worktree::last_activity(&git, &wt))
        / 3600.0;
    assert!(horas > 24.0);
    assert_eq!(
        Verdict::decide("superseded", true, false, &clase, horas, 24.0),
        Verdict::Retire { conserve: false }
    );
    worktree::remove(&git, &repo, &wt).unwrap();
    worktree::prune(&git, &repo);
    assert!(!wt.exists());
    // The branch survives the removal (nothing that holds work is lost):
    // the dev receipt path (`worktree.close`, RUST-64) retires it later.
    let ramas = git
        .correr(&repo, &["branch", "--list", "--format=%(refname:short)"])
        .unwrap();
    assert!(ramas.lines().any(|r| r == "dev/SUP-1"), "{ramas}");

    // Case 3: delivered without integration -> kept with its receipt state.
    let wt3 = worktree(&repo, tmp.path(), "ent-3", "dev/ENT-3");
    let clase3 = worktree::classify(&git, &repo, "main", &wt3, &[]).unwrap();
    assert_eq!(clase3, Class::Removable);
    assert!(matches!(
        Verdict::decide("delivered", true, false, &clase3, 48.0, 24.0),
        Verdict::Keep(_)
    ));
    assert!(wt3.exists());
}

#[test]
fn worktrees_terminal_con_cambio_se_guarda_en_conserva() {
    let tmp = casa();
    let git = GitCli;
    let repo = repo(tmp.path(), "repo");
    let wt = worktree(&repo, tmp.path(), "sup-4", "dev/SUP-4");
    std::fs::write(wt.join("cambio.txt"), "trabajo sin commitear").unwrap();

    let clase = worktree::classify(&git, &repo, "main", &wt, &[]).unwrap();
    assert_eq!(clase, Class::Dirty);
    age(&wt, 48.0);
    assert_eq!(
        Verdict::decide("superseded", true, false, &clase, 48.0, 24.0),
        Verdict::Retire { conserve: true }
    );
    let indice = tmp.path().join("indice-sup-4");
    let guardado = worktree::conserve(&git, &repo, &wt, &indice).unwrap();
    assert!(
        guardado.branch.starts_with("conserva/wt-wt-sup-4"),
        "{}",
        guardado.branch
    );
    worktree::remove(&git, &repo, &wt).unwrap();
    worktree::prune(&git, &repo);
    assert!(!wt.exists());
    let archivos = git
        .correr(&repo, &["ls-tree", "-r", "--name-only", &guardado.branch])
        .unwrap();
    assert!(archivos.lines().any(|a| a == "cambio.txt"), "{archivos}");
    insta::assert_snapshot!(guardado.branch, @"conserva/wt-wt-sup-4");
}
