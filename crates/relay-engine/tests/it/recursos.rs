//! RESOURCES-LIFECYCLE: one test per acceptance criterion.
//!
//! The core never names a language: which build output goes comes from
//! `[resources] build_dirs`; the decisions below only name worktrees,
//! branches, processes and temp dirs.

#![allow(clippy::unwrap_used)]

use relay_config::ProyectoConfig;
use relay_engine::recursos::{
    build_dirs, liberar_target, plan, plan_sweep, relieve_disk, remove_build_dirs, Candidate,
    Transition,
};
use serde_json::json;
use std::path::PathBuf;

/// A worktree with declared build output and one tracked file.
fn worktree_with_output(dirs: &[&str]) -> tempfile::TempDir {
    let wt = tempfile::tempdir().unwrap();
    for d in dirs {
        std::fs::create_dir_all(wt.path().join(d)).unwrap();
        std::fs::write(wt.path().join(d).join("blob.o"), b"output").unwrap();
    }
    std::fs::write(wt.path().join("kept.rs"), b"tracked").unwrap();
    wt
}

fn config_with(dirs: &[&str]) -> ProyectoConfig {
    let mut config = ProyectoConfig::vacia();
    config.resources = Some(relay_config::ResourcesCfg {
        cache: None,
        build_dirs: dirs.iter().map(|s| (*s).to_string()).collect(),
        heavy: None,
        seed_build_dirs: None,
    });
    config
}

// Criterion 1: `delivered` + idle session → processes freed, worktree stays.
#[test]
fn delivered_idle_frees_processes_and_keeps_the_worktree() {
    assert_eq!(
        plan(Transition::Delivered, false, false),
        relay_engine::recursos::Outcome::FreeProcesses
    );
    assert_eq!(
        plan(Transition::Delivered, false, true),
        relay_engine::recursos::Outcome::FreeProcesses,
        "unpushed work never blocks the delivered effect: the worktree stays anyway"
    );
    let wt = worktree_with_output(&["target"]);
    let pids = relay_engine::recursos::terminate_under(wt.path());
    assert!(pids.is_empty(), "no stray process in a fresh tempdir");
    assert!(wt.path().join("target").is_dir(), "the worktree stays");
}

// Criterion 2: PR registered → declared `build_dirs` gone, tracked intact.
#[test]
fn pr_registered_frees_declared_build_dirs_and_keeps_tracked_files() {
    assert_eq!(
        plan(Transition::PrRegistered, false, false),
        relay_engine::recursos::Outcome::FreeBuildDirs
    );
    let wt = worktree_with_output(&["target", "dist"]);
    let removed = remove_build_dirs(wt.path(), &build_dirs(&config_with(&["target", "dist"])));
    assert_eq!(removed, vec!["target".to_string(), "dist".to_string()]);
    assert!(wt.path().join("kept.rs").is_file(), "tracked files stay");
    // Escapes never apply: only output inside the worktree goes.
    let sibling = wt.path().parent().unwrap().join("outside-sibling");
    std::fs::create_dir_all(&sibling).unwrap();
    assert!(remove_build_dirs(
        wt.path(),
        &["../outside-sibling".to_string(), "/abs".to_string()]
    )
    .is_empty());
    assert!(sibling.is_dir());
    std::fs::remove_dir_all(&sibling).ok();
}

// Criterion 3: terminal transitions free everything when safe.
#[test]
fn terminal_transitions_free_all_when_idle_and_integrated() {
    use relay_engine::recursos::Outcome;
    assert_eq!(plan(Transition::Terminal, false, false), Outcome::FreeAll);
    let wt = tempfile::tempdir().unwrap();
    let id = format!("sweep-{}", std::process::id());
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join(&id)).unwrap();
    assert_eq!(
        relay_engine::recursos::temp_dirs_in(tmp.path(), &id).len(),
        1
    );
    assert_eq!(
        relay_engine::recursos::remove_temp_dirs_in(tmp.path(), &id).len(),
        1
    );
    assert!(relay_engine::recursos::temp_dirs_in(tmp.path(), &id).is_empty());
    assert!(wt.path().is_dir());
}

// Criterion 4: unpushed, unintegrated commit → the branch keeps the
// commits and the worktree goes: a terminal request has nobody left to work
// in it, and a kept worktree is never retired later.
#[test]
fn unpushed_unintegrated_work_keeps_the_branch_and_frees_the_worktree() {
    assert_eq!(
        plan(Transition::Terminal, false, true),
        relay_engine::recursos::Outcome::FreeWorktree
    );
    let rows = plan_sweep(
        vec![Candidate {
            directory: PathBuf::from("/wt-wip"),
            request: Some("p--9".into()),
            status: Some("superseded".into()),
        }],
        &|_| false,
        &|_| true,
    );
    assert_eq!(rows[0].action, "free-worktree");
    assert_eq!(
        rows[0].reason.as_deref(),
        Some(relay_engine::recursos::BRANCH_KEPT)
    );
}

// A missing branch holds nothing to protect: only a live branch can carry
// unpushed work (fail closed still applies to every other git failure).
#[test]
fn missing_branch_is_not_unpushed_work() {
    use relay_engine::recursos::unpushed_unintegrated;
    use relay_git::arbol::FalsoGit;
    use std::path::Path;
    let git = FalsoGit::default();
    assert!(!unpushed_unintegrated(
        &git,
        Path::new("/p"),
        "dev/gone",
        "base"
    ));
    let tip = "abc1234";
    let git = FalsoGit::default()
        .con("rev-parse refs/heads/dev/wip", Ok(tip))
        .con("merge-base --is-ancestor abc1234 origin/main", Err(""));
    assert!(unpushed_unintegrated(
        &git,
        Path::new("/p"),
        "dev/wip",
        "base"
    ));
}

// Criterion 5: live session → kept with the reason. Liveness is the one
// harness question (`ocupada` alive, idle/dead not, unanswerable
// fail-closed); a missing or empty session is not alive.
#[test]
fn live_session_keeps_the_worktree_with_the_reason() {
    use relay_engine::lanzador::encolar::Puerto;
    use relay_engine::reacciones::{viveza_de, Viveza};
    use relay_engine::recursos::{plan, Outcome, Transition};
    use relay_engine::recursos::{HARNESS_NO_CONSULTABLE, SESION_EN_CURSO};
    assert_eq!(plan(Transition::Terminal, false, false), Outcome::FreeAll);
    struct Falso {
        estado: Option<&'static str>,
    }
    impl Puerto for Falso {
        fn corriendo(&self, _e: &serde_json::Value) -> Option<bool> {
            self.estado.map(|e| e == "ocupada")
        }
        fn estado(&self, _sid: &str) -> Option<&'static str> {
            self.estado
        }
        fn turno_ok(&self, _sid: &str) -> bool {
            false
        }
    }
    // A record with only the session: the reading the retired
    // session-only `viveza` gave, now through the one owner.
    let ver = |sesion: Option<&serde_json::Value>,
               harness: Option<&str>,
               puerto: Option<&dyn Puerto>,
               pid_vivo: fn(i32) -> bool| {
        let registro = json!({"session": sesion.cloned().unwrap_or(serde_json::Value::Null), "harness": harness});
        viveza_de(&registro, puerto, pid_vivo, |_, _| false)
    };
    let viva = Falso {
        estado: Some("ocupada"),
    };
    let idle = Falso {
        estado: Some("inactiva"),
    };
    let ciega = Falso { estado: None };
    assert_eq!(
        ver(Some(&json!("ses_da94402fcffe")), None, Some(&viva), |_| {
            false
        }),
        Viveza::Viva
    );
    assert_eq!(
        ver(Some(&json!("ses_da94402fcffe")), None, Some(&idle), |_| {
            true
        }),
        Viveza::Muerta
    );
    assert_eq!(
        ver(Some(&json!("ses_da94402fcffe")), None, Some(&ciega), |_| {
            true
        }),
        Viveza::NoConsultable(relay_engine::reacciones::Razon::TiendaMuda)
    );
    assert_eq!(
        ver(Some(&json!("ses_da94402fcffe")), None, None, |_| true),
        Viveza::NoConsultable(relay_engine::reacciones::Razon::TiendaMuda)
    );
    assert_eq!(
        ver(Some(&json!("")), None, Some(&viva), |_| true),
        Viveza::Muerta
    );
    assert_eq!(ver(None, None, Some(&viva), |_| true), Viveza::Muerta);
    assert_eq!(SESION_EN_CURSO, "live session in the worktree");
    assert_eq!(HARNESS_NO_CONSULTABLE, "harness no consultable");
    assert_eq!(
        plan(Transition::Terminal, true, false),
        Outcome::Keep("live session in the worktree".to_string())
    );
    assert_eq!(
        plan(Transition::Delivered, true, false),
        Outcome::Keep("live session in the worktree".to_string())
    );
}

// Criterion 6: no `[resources]` → nothing language-specific is handled.
#[test]
fn without_resources_only_worktree_branch_and_processes_apply() {
    assert!(build_dirs(&ProyectoConfig::vacia()).is_empty());
    assert!(build_dirs(&config_with(&[])).is_empty());
    let wt = worktree_with_output(&["target"]);
    assert!(remove_build_dirs(wt.path(), &build_dirs(&ProyectoConfig::vacia())).is_empty());
    assert!(
        wt.path().join("target").is_dir(),
        "nothing declared, nothing removed"
    );
}

// DISCO-SUPERSEDED: a superseded request with a live session keeps the
// worktree but loses its declared build dirs; tracked files stay. Without
// `[resources]` the same transition keeps everything, as before; absolute
// and `..` declarations never leave the worktree.
#[test]
fn superseded_with_a_live_session_keeps_the_worktree_without_build_dirs() {
    use relay_engine::lanzador::encolar::Puerto;
    use relay_engine::recursos::on_superseded;
    use relay_git::arbol::FalsoGit;
    struct Ocupada;
    impl Puerto for Ocupada {
        fn corriendo(&self, _e: &serde_json::Value) -> Option<bool> {
            Some(true)
        }
        fn estado(&self, _sid: &str) -> Option<&'static str> {
            Some("ocupada")
        }
        fn turno_ok(&self, _sid: &str) -> bool {
            false
        }
    }
    let base = tempfile::tempdir().unwrap();
    let base_path = relay_core::fs::canonical(base.path()).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", base_path.join(".agent-relay"));
    let project = base_path.join("app");
    let gestion = base_path.join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::write(
        project.join(".agent-relay").join("proyecto.toml"),
        format!(
            "gestion = '{}'\n[resources]\nbuild_dirs = [\"target\", \"dist\"]\n",
            gestion.display()
        ),
    )
    .unwrap();
    let id = "T-1--PM-a--001";
    let dir = relay_core::fs::worktrees_root(&project).join(id);
    for d in ["target", "dist"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
        std::fs::write(dir.join(d).join("blob.o"), b"output").unwrap();
    }
    std::fs::write(dir.join("kept.rs"), b"tracked").unwrap();
    let entry = json!({"id": id, "project": project.to_string_lossy(),
        "branch": format!("dev/{id}"), "base": "abc123",
        "gestion": gestion.to_string_lossy(), "directory": dir.to_string_lossy(),
        "session": "ses_alive", "ticket": "T-1", "pm": "PM-a"});
    std::fs::write(root.join(".lanzar").join("log"), format!("{entry}\n")).unwrap();
    let receipt = json!({"id": id, "status": "superseded", "base": "abc123",
        "branch": format!("dev/{id}")});
    std::fs::write(
        root.join(".lanzar").join(format!("{id}.delivery")),
        receipt.to_string(),
    )
    .unwrap();
    let top = project.to_string_lossy().to_string();
    let porcelain = format!("worktree {top}\n");
    let git = FalsoGit::default()
        .con("rev-parse --show-toplevel", Ok(top.as_str()))
        .con("worktree list --porcelain", Ok(porcelain.as_str()));
    let out = on_superseded(&root, id, &git, Some(&Ocupada));
    assert_eq!(out["kept"], json!("live session in the worktree"), "{out}");
    assert!(
        out["freed"]
            .as_array()
            .is_some_and(|f| f.iter().any(|v| v == "build_dirs")),
        "{out}"
    );
    assert!(!dir.join("target").exists(), "declared build output goes");
    assert!(!dir.join("dist").exists(), "declared build output goes");
    assert!(dir.join("kept.rs").is_file(), "tracked files stay");
    assert!(dir.is_dir(), "the worktree itself stays");

    // Without `[resources]` the same live session keeps everything, as before.
    std::fs::write(
        project.join(".agent-relay").join("proyecto.toml"),
        format!("gestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    for d in ["target", "dist"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    let out = on_superseded(&root, id, &git, Some(&Ocupada));
    assert_eq!(out["kept"], json!("live session in the worktree"), "{out}");
    assert!(
        out["freed"].as_array().is_some_and(|f| f.is_empty()),
        "nothing declared, nothing freed: {out}"
    );
    assert!(dir.join("target").is_dir() && dir.join("dist").is_dir());

    // Absolute and `..` declarations never leave the worktree.
    std::fs::write(
        project.join(".agent-relay").join("proyecto.toml"),
        format!(
            "gestion = '{}'\n[resources]\nbuild_dirs = [\"/abs\", \"../outside\"]\n",
            gestion.display()
        ),
    )
    .unwrap();
    let sibling = base_path.join("outside");
    std::fs::create_dir_all(&sibling).unwrap();
    let out = on_superseded(&root, id, &git, Some(&Ocupada));
    assert!(
        out["freed"].as_array().is_some_and(|f| f.is_empty()),
        "escapes free nothing: {out}"
    );
    assert!(sibling.is_dir(), "outside the worktree stays");
    assert!(dir.join("target").is_dir() && dir.join("dist").is_dir());
}

// Criterion 7: the disk refusal names the resource, never «cupo lleno».
#[test]
fn the_disk_refusal_says_low_disk() {
    let (_, reason) = relay_engine_base::cupo::puede_lanzar(
        10,
        0,
        &relay_engine_base::cupo::Recursos {
            disco_libre_gb: 18.0,
            memoria_baja: false,
        },
        20.0,
    );
    let reason = reason.unwrap();
    assert!(
        reason.contains("disk") && !reason.contains("cupo"),
        "{reason}"
    );
}

// Criterion 8: the sweep plans terminal and no-receipt rows, keeps the rest.
#[test]
fn the_sweep_frees_terminal_and_orphan_rows_and_keeps_open_ones() {
    let dir = |n: &str| PathBuf::from(format!("/wt-{n}"));
    let rows = plan_sweep(
        vec![
            Candidate {
                directory: dir("old"),
                request: Some("p--1".into()),
                status: Some("superseded".into()),
            },
            Candidate {
                directory: dir("gone"),
                request: None,
                status: None,
            },
            Candidate {
                directory: dir("done"),
                request: Some("p--2".into()),
                status: Some("delivered".into()),
            },
            Candidate {
                directory: dir("live"),
                request: Some("p--3".into()),
                status: Some("lanzado".into()),
            },
            Candidate {
                directory: dir("busy"),
                request: Some("p--4".into()),
                status: Some("closed".into()),
            },
        ],
        &|d| d == dir("busy"),
        &|_| false,
    );
    let action = |d: &str| {
        rows.iter()
            .find(|r| r.directory == dir(d))
            .map(|r| r.action.as_str())
            .unwrap()
            .to_string()
    };
    assert_eq!(action("old"), "free-all");
    assert_eq!(action("gone"), "free-all");
    assert_eq!(action("done"), "free-processes");
    assert_eq!(action("live"), "keep");
    assert_eq!(action("busy"), "keep");
    assert!(rows
        .iter()
        .all(|r| r.action != "free-all" || r.reason.is_none()));
}

/// Terminal-receipt reconciliation only touches terminal receipts whose
/// worktree still exists, and still fails closed without a launch entry.
#[test]
fn reconcile_terminal_skips_open_receipts_and_missing_worktrees() {
    let root = tempfile::tempdir().unwrap();
    let lanzar = root.path().join(".lanzar");
    std::fs::create_dir_all(&lanzar).unwrap();
    let vivo = tempfile::tempdir().unwrap();
    let recibos = [
        (
            "A--PM--1",
            "delivered",
            vivo.path().to_string_lossy().to_string(),
        ),
        (
            "B--PM--2",
            "superseded",
            "/nonexistent/relay/worktree".to_string(),
        ),
        (
            "C--PM--3",
            "descartado",
            vivo.path().to_string_lossy().to_string(),
        ),
    ];
    for (id, status, dir) in &recibos {
        let cuerpo = json!({"id": id, "status": status, "directory": dir});
        std::fs::write(lanzar.join(format!("{id}.delivery")), cuerpo.to_string()).unwrap();
    }
    let lines = crate::reconcile_terminal(root.path(), &relay_git::arbol::GitCli, None);
    // PODA-PAREJA: a kept worktree is reported with its reason, never
    // silent; open and missing-directory receipts still say nothing.
    assert_eq!(
        lines,
        vec!["recursos C--PM--3: kept no launch entry".to_string()],
        "{lines:?}"
    );
    assert!(vivo.path().is_dir(), "no launch entry keeps the worktree");
}

// DESCARTE-LIBERA-TARGET: `<worktree>/target` goes with its bytes reported,
// code and worktree stay; anything but a real dir inside the worktree frees
// nothing and never fails.
#[test]
fn liberar_target_removes_only_target_and_reports_its_bytes() {
    let wt = tempfile::tempdir().unwrap();
    let target = wt.path().join("target");
    std::fs::create_dir_all(target.join("debug")).unwrap();
    std::fs::write(target.join("debug").join("blob.o"), vec![7u8; 512]).unwrap();
    std::fs::write(target.join("top.o"), vec![7u8; 64]).unwrap();
    std::fs::write(wt.path().join("codigo.rs"), b"fn main() {}").unwrap();
    assert_eq!(liberar_target(wt.path()), 576);
    assert!(!target.exists(), "target goes");
    assert!(wt.path().join("codigo.rs").is_file(), "code stays");
    assert!(wt.path().is_dir(), "the worktree stays");
    // Idempotent: a missing `target` frees nothing and never fails.
    assert_eq!(liberar_target(wt.path()), 0);
    // A file or symlink in `target`'s place is never touched.
    std::fs::write(&target, b"not a dir").unwrap();
    assert_eq!(liberar_target(wt.path()), 0);
    assert!(target.is_file(), "a file named target stays");
    std::fs::remove_file(&target).unwrap();
    #[cfg(unix)]
    {
        let fuera = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(fuera.path(), &target).unwrap();
        std::fs::write(fuera.path().join("afuera.o"), vec![7u8; 100]).unwrap();
        assert_eq!(liberar_target(wt.path()), 0);
        assert!(fuera.path().join("afuera.o").is_file(), "outside stays");
    }
}

// ENTREGA-LIBERA-TARGET: a delivered request whose worktree is a real git
// repo with declared build output. The session decides the effect.
struct MundoEntregado {
    _base: tempfile::TempDir,
    project: PathBuf,
    root: PathBuf,
    id: String,
    dir: PathBuf,
    head: String,
}

fn git_en(dir: &std::path::Path, args: &[&str]) -> String {
    let salida = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(salida.status.success(), "git {args:?} en {}", dir.display());
    String::from_utf8_lossy(&salida.stdout).trim().to_string()
}

fn mundo_entregado(sesion: Option<serde_json::Value>) -> MundoEntregado {
    let base = tempfile::tempdir().unwrap();
    let base_path = relay_core::fs::canonical(base.path()).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", base_path.join(".agent-relay"));
    let project = base_path.join("app");
    let gestion = base_path.join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::write(
        project.join(".agent-relay").join("proyecto.toml"),
        format!(
            "gestion = '{}'\n[resources]\nbuild_dirs = [\"target\"]\n",
            gestion.display()
        ),
    )
    .unwrap();
    let id = "T-9--PM-a--001".to_string();
    let dir = relay_core::fs::worktrees_root(&project).join(&id);
    std::fs::create_dir_all(&dir).unwrap();
    relay_core::testkit::repo::init(&dir).unwrap();
    git_en(&dir, &["config", "user.email", "t@t.t"]);
    git_en(&dir, &["config", "user.name", "t"]);
    std::fs::write(dir.join("kept.rs"), b"tracked").unwrap();
    git_en(&dir, &["add", "kept.rs"]);
    git_en(&dir, &["commit", "-qm", "base"]);
    // Untracked build output, the usual shape of `target/`.
    std::fs::create_dir_all(dir.join("target")).unwrap();
    std::fs::write(dir.join("target").join("blob.o"), b"output").unwrap();
    let head = git_en(&dir, &["rev-parse", "HEAD"]);
    let mut entry = json!({"id": id, "project": project.to_string_lossy(),
        "branch": format!("dev/{id}"), "base": "abc123",
        "gestion": gestion.to_string_lossy(), "directory": dir.to_string_lossy(),
        "ticket": "T-9", "pm": "PM-a"});
    if let Some(sesion) = sesion {
        entry["session"] = sesion;
    }
    std::fs::write(root.join(".lanzar").join("log"), format!("{entry}\n")).unwrap();
    let receipt = json!({"id": id, "status": "delivered", "base": "abc123",
        "branch": format!("dev/{id}")});
    std::fs::write(
        root.join(".lanzar").join(format!("{id}.delivery")),
        receipt.to_string(),
    )
    .unwrap();
    MundoEntregado {
        _base: base,
        project,
        root,
        id,
        dir,
        head,
    }
}

fn falso_git_para(project: &std::path::Path) -> (String, String) {
    let top = project.to_string_lossy().to_string();
    let porcelain = format!("worktree {top}\n");
    (top, porcelain)
}

// ENTREGA-LIBERA-TARGET 1: delivered with a dead session frees the declared
// `target/` and keeps the worktree, its tracked files and its commits.
#[test]
fn delivered_con_sesion_muerta_libera_target_y_conserva_commits() {
    use relay_engine::recursos::on_delivered;
    use relay_git::arbol::FalsoGit;
    let m = mundo_entregado(None);
    let (top, porcelain) = falso_git_para(&m.project);
    let git = FalsoGit::default()
        .con("rev-parse --show-toplevel", Ok(top.as_str()))
        .con("worktree list --porcelain", Ok(porcelain.as_str()));
    let out = on_delivered(&m.root, &m.id, &git, None);
    assert!(
        out["freed"]
            .as_array()
            .is_some_and(|f| f.iter().any(|v| v == "build_dirs")),
        "{out}"
    );
    assert!(
        !m.dir.join("target").exists(),
        "declared build output goes: {out}"
    );
    assert!(m.dir.join("kept.rs").is_file(), "tracked files stay");
    assert!(m.dir.is_dir(), "the worktree stays");
    assert_eq!(
        git_en(&m.dir, &["rev-parse", "HEAD"]),
        m.head,
        "commits stay"
    );
}

// ENTREGA-LIBERA-TARGET 2: delivered with a live session keeps everything,
// `target/` included.
#[test]
fn delivered_con_sesion_viva_conserva_target() {
    use relay_engine::lanzador::encolar::Puerto;
    use relay_engine::recursos::on_delivered;
    use relay_git::arbol::FalsoGit;
    struct Ocupada;
    impl Puerto for Ocupada {
        fn corriendo(&self, _e: &serde_json::Value) -> Option<bool> {
            Some(true)
        }
        fn estado(&self, _sid: &str) -> Option<&'static str> {
            Some("ocupada")
        }
        fn turno_ok(&self, _sid: &str) -> bool {
            false
        }
    }
    let m = mundo_entregado(Some(json!("ses_viva")));
    let (top, porcelain) = falso_git_para(&m.project);
    let git = FalsoGit::default()
        .con("rev-parse --show-toplevel", Ok(top.as_str()))
        .con("worktree list --porcelain", Ok(porcelain.as_str()));
    let out = on_delivered(&m.root, &m.id, &git, Some(&Ocupada));
    assert_eq!(out["kept"], json!("live session in the worktree"), "{out}");
    assert!(
        out["freed"].as_array().is_some_and(|f| f.is_empty()),
        "{out}"
    );
    assert!(
        m.dir.join("target").join("blob.o").is_file(),
        "build output stays"
    );
    assert!(m.dir.join("kept.rs").is_file(), "tracked files stay");
}

// MAQUINA-DESPIERTA-Y-DISCO: with simulated low disk the relief deletes
// the orphan gate tree and keeps the live one, and trims the installed
// skill target to the `skill` profile.
#[test]
fn relieve_disk_retira_huerfanos_y_recorta_el_target() {
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("tmp");
    std::fs::create_dir_all(&root).unwrap();
    // Orphan: a surely-dead pid in the gate-tree shape, with payload.
    let huerfano = root.join("g-2147483647-abc");
    std::fs::create_dir_all(huerfano.join("target")).unwrap();
    std::fs::write(huerfano.join("target").join("a.o"), vec![7u8; 1024]).unwrap();
    // Live: this process's own pid stays, with its payload.
    let vivo = root.join(format!("g-{}-abc", std::process::id()));
    std::fs::create_dir_all(vivo.join("target")).unwrap();
    std::fs::write(vivo.join("target").join("a.o"), vec![7u8; 1024]).unwrap();
    // A foreign name is never relay prey.
    let ajeno = root.join("owner-checkout");
    std::fs::create_dir_all(&ajeno).unwrap();
    // Installed skill with three profile dirs.
    let skill = base.path().join("skill");
    for perfil in ["skill", "debug", "release"] {
        let dir = skill.join("target").join(perfil);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("blob.rlib"), vec![9u8; 2048]).unwrap();
    }
    let repo = base.path().join("repo");
    let gestion = base.path().join("gestion");
    std::fs::create_dir_all(gestion.join("inbox")).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    let lineas = relieve_disk(base.path(), &[(repo, gestion)], &skill, &[root]);
    assert!(!huerfano.exists(), "the orphan gate tree goes: {lineas:?}");
    assert!(vivo.is_dir(), "the live tree stays: {lineas:?}");
    assert!(ajeno.is_dir(), "foreign names stay: {lineas:?}");
    assert!(!skill.join("target").join("debug").exists());
    assert!(!skill.join("target").join("release").exists());
    assert!(
        skill.join("target").join("skill").is_dir(),
        "the skill profile stays: {lineas:?}"
    );
    assert!(lineas.iter().any(|l| l.contains("huérfanos")), "{lineas:?}");
    assert!(
        lineas.iter().any(|l| l.contains("target de la skill")),
        "{lineas:?}"
    );
}
