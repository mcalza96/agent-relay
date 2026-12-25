//! FIRMA-CUBRE-SYNC: `avisar` must not ask for a signature the current
//! one already covers (a clean sync with main), must ask exactly as
//! before when the head carries new lines, and `aprobar` over a live
//! queue row must report `merge_auto.estado == "en-cola"`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_avisos::testkit::EntornoFalso;
use relay_core::testkit::github::FakeGitHub;
use relay_engine_base::firmante::{Firmante, Sistema};
use relay_engine_entrega::aprobar::{aprobar, Aprobacion};
use relay_engine_entrega::aviso_pr::{avisar, Aviso};
use relay_git::arbol::{FalsoGit, GitCli};
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SIGN_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn run_git(repo: &Path, args: &[&str]) -> String {
    let output = run_git_may_fail(repo, args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn run_git_may_fail(repo: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap()
}

fn commit_file(repo: &Path, relative: &str, text: &str) -> String {
    let path = repo.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-qm", relative]);
    run_git(repo, &["rev-parse", "HEAD"])
}

struct SyncCase {
    _repo: tempfile::TempDir,
    _gestion: tempfile::TempDir,
    root: PathBuf,
    project: String,
    base: String,
    head: String,
}

/// A PR signed on the `pr` branch, then synced with a divergent main:
/// cleanly (disjoint files) or through a conflict resolved with a
/// brand-new line. The signature row and the delivered receipt point
/// at the synced head, as `registrar-pr` leaves them.
fn sync_case(with_conflict: bool) -> SyncCase {
    let repo = tempfile::tempdir().unwrap();
    let project = repo.path();
    run_git(project, &["init", "-q", "-b", "main"]);
    run_git(project, &["config", "user.email", "t@t"]);
    run_git(project, &["config", "user.name", "t"]);
    let base = commit_file(project, "shared.txt", "base\n");
    run_git(project, &["checkout", "-q", "-b", "pr"]);
    let signed_sha = if with_conflict {
        commit_file(project, "shared.txt", "pr line\n")
    } else {
        commit_file(project, "pr.txt", "pr\n")
    };
    run_git(project, &["checkout", "-q", "main"]);
    let main_sha = if with_conflict {
        commit_file(project, "shared.txt", "main line\n")
    } else {
        commit_file(project, "main.txt", "main\n")
    };
    run_git(
        project,
        &["update-ref", "refs/remotes/origin/main", &main_sha],
    );
    run_git(project, &["checkout", "-q", "pr"]);
    if with_conflict {
        let output = run_git_may_fail(project, &["merge", "--no-edit", "main"]);
        assert!(
            !output.status.success(),
            "the sync must conflict first: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        std::fs::write(
            project.join("shared.txt"),
            "base\npr line\nmain line\nbrand new line\n",
        )
        .unwrap();
        run_git(project, &["add", "shared.txt"]);
        run_git(project, &["commit", "-qm", "sync main"]);
    } else {
        run_git(project, &["merge", "-q", "-m", "sync main", "main"]);
    }
    let head = run_git(project, &["rev-parse", "HEAD"]);

    let gestion_dir = tempfile::tempdir().unwrap();
    let gestion = gestion_dir.path().to_path_buf();
    let root = gestion.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    std::fs::write(
        gestion.join(".sesiones/aprobaciones.jsonl"),
        format!(
            "{}\n",
            json!({"pr": 9, "sha": signed_sha, "por": "po",
                   "fecha": "2026-12-12T12:00:00+00:00",
                   "harness": "claude", "sesion": "s1"})
        ),
    )
    .unwrap();
    let receipt = json!({"id": "T-9--PM-x--1", "pr": 9, "pr_head": head,
                         "project": project.to_str().unwrap(), "status": "delivered"});
    std::fs::write(
        root.join(".lanzar/T-9--PM-x--1.delivery"),
        receipt.to_string(),
    )
    .unwrap();
    // The frozen files become events once, as the real migration does: the
    // signature of `signed_sha` reaches the event log the readers use.
    let mut db = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
    relay_log::importar(&mut db, &root).unwrap();
    let project_string = project.to_str().unwrap().to_string();
    SyncCase {
        _repo: repo,
        _gestion: gestion_dir,
        root,
        project: project_string,
        base,
        head,
    }
}

fn call_avisar(case: &SyncCase) -> Option<String> {
    let entry = json!({"id": "T-9--PM-x--1", "project": case.project,
                       "base": case.base, "pm": "PM-x"});
    let data = json!({"pr": 9, "pr_head": case.head, "pr_repo": "o/r"});
    let world = entorno();
    avisar(&Aviso {
        root: &case.root,
        entry: &entry,
        data: &data,
        git: &GitCli,
        entorno: &world,
        prefirma: None,
    })
    .unwrap()
}

fn mailbox_text(root: &Path) -> String {
    let mut out = String::new();
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            if entry.path().extension().is_some_and(|x| x == "md") {
                out.push_str(&std::fs::read_to_string(entry.path()).unwrap_or_default());
            }
        }
    }
    out
}

fn status_notices(case: &SyncCase) -> String {
    let base = relay_log::conectar(&relay_log::ruta_db(&case.root)).unwrap();
    relay_log::notice::state_texts(&base)
        .unwrap_or_default()
        .into_iter()
        .map(|(texto, _)| texto)
        .collect::<Vec<_>>()
        .join("\n")
}

/// PUNTO-UNICO-MERGE: a clean sync with main is covered by the signature of
/// the head it came from (`misma_fusion`), so the notice asks nothing: it
/// asks what `merge_decision` decides, the same question the merge makes.
#[test]
fn a_clean_sync_covered_by_the_signature_asks_for_nothing() {
    let case = sync_case(false);
    assert_eq!(call_avisar(&case), None, "the covered sync asks nothing");
    let mail = mailbox_text(&case.root);
    assert!(!mail.contains("[encargo] PR #9"), "{mail}");
    assert!(
        !mail.contains(&format!("[pr:o/r#9@{}]", case.head)),
        "{mail}"
    );
}

#[test]
fn a_head_with_a_new_line_in_the_resolution_still_asks_for_the_signature() {
    let case = sync_case(true);
    assert!(call_avisar(&case).is_some(), "the encargo went out");
    let mail = mailbox_text(&case.root);
    assert!(mail.contains("[encargo] PR #9"), "{mail}");
    assert!(
        mail.contains(&format!("[pr:o/r#9@{}]", case.head)),
        "{mail}"
    );
    assert!(
        !status_notices(&case).contains("[estado] signature of"),
        "{}",
        status_notices(&case)
    );
}

struct NoOne;

impl Sistema for NoOne {
    fn var(&self, _: &str) -> Option<String> {
        None
    }
    fn yo(&self) -> i64 {
        1
    }
    fn tabla(&self) -> Option<HashMap<String, (i64, String)>> {
        None
    }
    fn inicio(&self, _: i64) -> Option<String> {
        None
    }
}

struct ApprovalCase {
    _base: tempfile::TempDir,
    root: PathBuf,
    gestion: PathBuf,
}

fn approval_case() -> ApprovalCase {
    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let project = base.join("app");
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir(project.join(".git")).unwrap();
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!(
            "gestion = '{}'\nmerge_autoriza = [\"po\", \"tecnica\"]\n",
            gestion.display()
        ),
    )
    .unwrap();
    std::fs::write(
        root.join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"claude\"\n[roles.tecnica]\nbuzon = \"claude\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join(".lanzar/log"),
        format!("{}\n", json!({"id": "T-1", "project": project})),
    )
    .unwrap();
    ApprovalCase {
        _base: d,
        root,
        gestion,
    }
}

#[test]
fn signing_over_a_live_queue_row_does_not_write_it() {
    let case = approval_case();
    std::fs::create_dir_all(case.gestion.join(".sesiones")).unwrap();
    let live_row = json!({"id": "G-3406", "seq": 1, "proyecto": "app",
                          "tipo": "merge", "pr": 7, "head": SIGN_SHA,
                          "estado": "encolado"});
    std::fs::write(
        case.gestion.join(".sesiones/gate-cola.jsonl"),
        format!("{live_row}\n"),
    )
    .unwrap();
    let system = NoOne;
    let signer = Firmante {
        root: &case.root,
        adapters: &[],
        propio: "opencode",
        sistema: &system,
    };
    let forge = FakeGitHub::default();
    // APROBAR-VE-CANDADOS: scripted git answers an empty diff for the
    // lock judge (this fixture's head deletes nothing).
    let main = "b".repeat(40);
    let base = "c".repeat(40);
    let git = FalsoGit::default()
        .con("rev-parse refs/remotes/origin/main", Ok(main.as_str()))
        .con(&format!("rev-parse {SIGN_SHA}^{{commit}}"), Ok(SIGN_SHA))
        .con(&format!("merge-base {main} {SIGN_SHA}"), Ok(base.as_str()))
        .con(&format!("diff --unified=3 {base} {SIGN_SHA} --"), Ok(""));
    let row = aprobar(&Aprobacion {
        root: &case.root,
        pr: 7,
        sha: SIGN_SHA,
        nota: Some("ok"),
        candados_ok: None,
        borrado_ok: None,
        ventana_away: false,
        sin_preview: false,
        buzon: "claude",
        firmante: &signer,
        git: &git,
        forja: &forge,
        relay: Path::new("/nonexistent/bin/relay"),
        sin_revisores: None,
    })
    .unwrap();
    // FLUJO-FIRMA-AL-DRENADOR: la firma registra y reporta lo que falta; no
    // escribe la cola.
    assert_eq!(row["merge_auto"]["estado"], "no-encolado", "{row}");
    let queue_text =
        std::fs::read_to_string(case.gestion.join(".sesiones/gate-cola.jsonl")).unwrap();
    let queue: Vec<&str> = queue_text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect();
    assert_eq!(queue.len(), 1, "the live row is the only queue row");
    assert!(queue[0].contains("G-3406"), "{}", queue[0]);
}

fn entorno() -> EntornoFalso {
    EntornoFalso {
        destinos: vec!["PO".to_string()],
        asistente: "assistant".to_string(),
        ..EntornoFalso::default()
    }
}
