//! `relay gate tests-avisar`: one `[encargo]` per flaky or slow test, never
//! twice while its `[encargo]` stays open, and stale objects close when the
//! test stops showing up. The mailbox comes from the project config
//! (`po_que_mergea`), never from a flag; the checkout comes from the
//! projects registry.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

fn relay(args: &[&str], casa: &Path) -> (i32, String, String) {
    let mut cmd = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")));
    cmd.args(args);
    cmd.env("SCRUM_TEST_REPO", "1");
    cmd.env("AGENT_RELAY_DIR", casa);
    match cmd.output() {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        ),
        Err(e) => (-1, String::new(), e.to_string()),
    }
}

fn gate_row(tree: &str, pruebas: Value) -> Value {
    json!({
        "inicio": "2026-12-14T10:00:00Z",
        "proyecto": "demo",
        "tree": tree,
        "sha": tree,
        "etapa": "mergear",
        "resultado": "ok",
        "espera_s": 1.0,
        "duracion_s": 102,
        "suite_s": 100.0,
        "preparacion_s": 2.0,
        "fases": {"suite": 100.0},
        "tests": {"corridos": 2, "fallidos": 0, "errores": 0, "saltados": 0},
        "fallos": [],
        "pruebas": pruebas,
    })
}

fn seed_rows(gestion: &Path) {
    let failing = json!([
        {"id": "m::hog", "seconds": 90.0, "status": "passed", "flaky": false},
        {"id": "m::wobbly", "seconds": 1.0, "status": "failed", "flaky": false},
    ]);
    let passing = json!([
        {"id": "m::hog", "seconds": 90.0, "status": "passed", "flaky": false},
        {"id": "m::wobbly", "seconds": 1.0, "status": "passed", "flaky": false},
    ]);
    relay_log::gate::record_at(gestion, &gate_row("tree-a", failing)).unwrap();
    relay_log::gate::record_at(gestion, &gate_row("tree-a", passing)).unwrap();
}

fn seed_pair(gestion: &Path, tree: &str) {
    // Only the wobbly case: its seconds stay far under the slow share, so
    // the pass isolates the flaky gate.
    let failing = json!([
        {"id": "m::wobbly", "seconds": 1.0, "status": "failed", "flaky": false},
    ]);
    let passing = json!([
        {"id": "m::wobbly", "seconds": 1.0, "status": "passed", "flaky": false},
    ]);
    relay_log::gate::record_at(gestion, &gate_row(tree, failing)).unwrap();
    relay_log::gate::record_at(gestion, &gate_row(tree, passing)).unwrap();
}

fn registered_repo(casa: &Path, gestion: &Path) {
    let repo = casa.parent().unwrap().join("checkout");
    std::fs::create_dir_all(repo.join(".agent-relay")).unwrap();
    std::fs::write(
        repo.join(".agent-relay").join("proyecto.toml"),
        "[roles.po]\nbuzon = \"PO-demo\"\nacciones = [\"aprobar:po\"]\n\n\
         [roles.tecnica]\nbuzon = \"PO-merge\"\nacciones = [\"mergear\"]\n",
    )
    .unwrap();
    std::fs::write(
        casa.join("proyectos.toml"),
        format!(
            "[[proyecto]]\nrepo = \"{}\"\ngestion = \"{}\"\n",
            repo.display(),
            gestion.display()
        ),
    )
    .unwrap();
}

#[test]
fn tests_avisar_resends_only_on_new_runs() {
    let dir = tempfile::tempdir().unwrap();
    let gestion = dir.path().join("gestion");
    std::fs::create_dir_all(gestion.join("inbox")).unwrap();
    let casa = dir.path().join("casa");
    std::fs::create_dir_all(&casa).unwrap();
    registered_repo(&casa, &gestion);
    seed_pair(&gestion, "tree-a");

    let g = gestion.to_string_lossy().to_string();
    let (code, out, err) = relay(&["gate", "tests-avisar", &g, "--dias", "3650"], &casa);
    assert_eq!(code, 0, "tests-avisar must succeed: {err}");
    assert!(
        out.contains("gate-test:demo:m::wobbly"),
        "flaky test sent: {out}"
    );
    assert_eq!(mailbox_rows(&gestion, "PO-merge").len(), 1);

    // Same runs, second pass: the open commitment covers the same object,
    // test and run set, so nothing goes out again.
    let (code2, out2, err2) = relay(&["gate", "tests-avisar", &g, "--dias", "3650"], &casa);
    assert_eq!(code2, 0, "rerun must succeed: {err2}");
    assert!(
        out2.contains("0 sent"),
        "no repeat on the same runs: {out2}"
    );
    assert_eq!(mailbox_rows(&gestion, "PO-merge").len(), 1);

    // New runs on another tree: fresh evidence, the notice fires again.
    seed_pair(&gestion, "tree-b");
    let (code3, out3, err3) = relay(&["gate", "tests-avisar", &g, "--dias", "3650"], &casa);
    assert_eq!(code3, 0, "third run must succeed: {err3}");
    assert!(
        out3.contains("gate-test:demo:m::wobbly"),
        "new runs re-notify: {out3}"
    );
    assert_eq!(mailbox_rows(&gestion, "PO-merge").len(), 2);
    assert!(
        open_objects(&gestion).contains(&"gate-test:demo:m::wobbly".to_string()),
        "one object still open"
    );
}

fn open_objects(gestion: &Path) -> Vec<String> {
    let inbox = relay_core::inbox::resolve_inbox(gestion);
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
    relay_log::compromiso::abiertos(&base)
        .unwrap()
        .into_iter()
        .filter_map(|e| e.objeto)
        .collect()
}

fn mailbox_rows(gestion: &Path, buzon: &str) -> Vec<String> {
    let inbox = relay_core::inbox::resolve_inbox(gestion);
    let text = std::fs::read_to_string(inbox.join(format!("{buzon}.md"))).unwrap_or_default();
    text.lines()
        .filter(|l| l.trim_start().starts_with("| M-"))
        .map(str::to_string)
        .collect()
}

#[test]
fn tests_avisar_sends_once_per_test_and_closes_stale() {
    let dir = tempfile::tempdir().unwrap();
    let gestion = dir.path().join("gestion");
    std::fs::create_dir_all(gestion.join("inbox")).unwrap();
    // Registered checkout: the mailbox is the one that merges, from the
    // project config; no `--po` flag exists.
    let repo = dir.path().join("checkout");
    std::fs::create_dir_all(repo.join(".agent-relay")).unwrap();
    std::fs::write(
        repo.join(".agent-relay").join("proyecto.toml"),
        "[roles.po]\nbuzon = \"PO-demo\"\nacciones = [\"aprobar:po\"]\n\n\
         [roles.tecnica]\nbuzon = \"PO-merge\"\nacciones = [\"aprobar:tecnica\", \"mergear\"]\n",
    )
    .unwrap();
    let casa = dir.path().join("casa");
    std::fs::create_dir_all(&casa).unwrap();
    std::fs::write(
        casa.join("proyectos.toml"),
        format!(
            "[[proyecto]]\nrepo = \"{}\"\ngestion = \"{}\"\n",
            repo.display(),
            gestion.display()
        ),
    )
    .unwrap();
    // A stale object from a test that no longer shows up.
    let inbox = relay_core::inbox::resolve_inbox(&gestion);
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
    relay_log::compromiso::abrir(
        &base,
        "PO-merge",
        "M-old",
        "gate-cola",
        "2026-12-10T10:00:00Z",
        Some("gate-test:demo:m::gone"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .unwrap();
    // m::hog already owed: its notice must not repeat.
    relay_log::compromiso::abrir(
        &base,
        "PO-merge",
        "M-hog",
        "gate-cola",
        "2026-12-10T10:00:00Z",
        Some("gate-test:demo:m::hog"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .unwrap();
    drop(base);
    seed_rows(&gestion);

    let g = gestion.to_string_lossy().to_string();
    let (code, out, err) = relay(&["gate", "tests-avisar", &g, "--dias", "3650"], &casa);
    assert_eq!(code, 0, "tests-avisar must succeed: {err}");
    assert!(
        out.contains("gate-test:demo:m::wobbly"),
        "flaky test sent: {out}"
    );
    assert!(
        !out.contains("sent M- gate-test:demo:m::hog"),
        "open encargo never repeats: {out}"
    );
    let rows = mailbox_rows(&gestion, "PO-merge");
    assert_eq!(rows.len(), 1, "only the flaky test goes out");
    assert!(rows[0].contains("[encargo]"), "the notice is an encargo");
    assert!(
        mailbox_rows(&gestion, "PO-demo").is_empty() && mailbox_rows(&gestion, "PO").is_empty(),
        "the mailbox is the one that merges, from the project config"
    );

    // The open slow object stays open; the gone one closed.
    let open = open_objects(&gestion);
    assert!(open.contains(&"gate-test:demo:m::hog".to_string()));
    assert!(open.contains(&"gate-test:demo:m::wobbly".to_string()));
    assert!(
        !open.contains(&"gate-test:demo:m::gone".to_string()),
        "stale objects close"
    );

    // A second run sends nothing new: both objects stay open.
    let (code2, out2, err2) = relay(&["gate", "tests-avisar", &g, "--dias", "3650"], &casa);
    assert_eq!(code2, 0, "rerun must succeed: {err2}");
    assert!(out2.contains("0 sent"), "no repeat while open: {out2}");
    assert_eq!(mailbox_rows(&gestion, "PO-merge").len(), 1);
}
