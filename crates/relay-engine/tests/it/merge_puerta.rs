//! `merge_cadena::puerta_completa` over a real repo and a real gate run:
//! infrastructure gives no verdict (the PR keeps its approval and its turn);
//! only what the PR's own tree causes returns it.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::repo::{Builder, Repo};
use relay_engine_merge::merge_cadena::{puerta_completa, Puerta, PuertaMerge};
use std::path::Path;

const PASS: &str = r#"<testsuite tests="1" failures="0" errors="0"><testcase classname="m" name="a"/></testsuite>"#;
const FAIL: &str = r#"<testsuite tests="1" failures="1" errors="0"><testcase classname="m" name="a"><failure message="x"/></testcase></testsuite>"#;

/// The gate runs `gate.sh`; a PR changes the script to change the outcome.
const CONFIG: &str = "gate = \"sh gate.sh\"\njunit = \"r/a.xml\"\n";
const GREEN: &str = "mkdir -p r && cp fx/pass.xml r/a.xml\n";
const RED: &str = "mkdir -p r && cp fx/fail.xml r/a.xml\n";

struct Case {
    repo: Repo,
    gestion: tempfile::TempDir,
    base: String,
    fusion: String,
}

/// `main` with `gate.sh` = `on_main`, and F: main plus a PR whose files are
/// `pr_files`.
fn case(on_main: &str, pr_files: &[(&str, &str)]) -> Case {
    let mut repo = Repo::with(
        Builder::new()
            .config(CONFIG)
            .file("fx/pass.xml", PASS)
            .file("fx/fail.xml", FAIL)
            .file("gate.sh", on_main),
    )
    .unwrap();
    relay_gate::arbol_generado::escribir_vigente(repo.app()).unwrap();
    let base = repo.commit("vigente").unwrap();
    repo.git(&["push", "-q", "origin", "main"]).unwrap();
    repo.git(&["checkout", "-q", "-b", "dev"]).unwrap();
    repo.write("dev.txt", "d\n").unwrap();
    for (path, text) in pr_files {
        repo.write(path, text).unwrap();
    }
    repo.commit("dev").unwrap();
    repo.git(&["checkout", "-q", "main"]).unwrap();
    repo.git(&["merge", "-q", "--no-ff", "-m", "F", "dev"])
        .unwrap();
    let fusion = repo.git(&["rev-parse", "HEAD"]).unwrap();
    Case {
        repo,
        gestion: tempfile::tempdir().unwrap(),
        base: base.trim().to_string(),
        fusion: fusion.trim().to_string(),
    }
}

fn judge(c: &Case) -> Puerta {
    let gate = PuertaMerge {
        project: c.repo.app(),
        gestion: c.gestion.path(),
        tool: Path::new("/no/tool"),
        numero: 7,
        ticket: None,
        candados_ok: None,
        lote: None,
        espera_s: 0.0,
    };
    puerta_completa(&gate, &c.fusion, &c.base, None)
}

fn book_path(c: &Case) -> std::path::PathBuf {
    relay_log::ruta_db(&relay_core::inbox::resolve_inbox(c.gestion.path()))
}

/// The event store of the case, held by another writer until dropped.
fn lock_book(c: &Case) -> rusqlite::Connection {
    let path = book_path(c);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let holder = rusqlite::Connection::open(&path).unwrap();
    holder
        .execute_batch("CREATE TABLE held (x); BEGIN EXCLUSIVE; INSERT INTO held VALUES (1);")
        .unwrap();
    holder
}

/// G-4101: the suite passed and its row could not be written. That is not
/// green (nothing enters main) and not this PR's red (it is not returned).
#[test]
fn a_locked_event_store_gives_no_verdict() {
    let c = case(GREEN, &[]);
    let _holder = lock_book(&c);
    let gate = judge(&c);
    assert!(
        matches!(&gate, Puerta::Tope(d) if d.contains("locked")),
        "{gate:?}"
    );
}

/// The other side: a failing test stays this PR's red when its row cannot be
/// written (a directory where the store goes fails at once, without the wait
/// of a lock).
#[test]
fn a_failing_test_is_red_even_when_the_event_store_cannot_be_written() {
    let c = case(GREEN, &[("gate.sh", RED)]);
    std::fs::create_dir_all(book_path(&c)).unwrap();
    let gate = judge(&c);
    assert!(matches!(gate, Puerta::Rojo(_)), "{gate:?}");
}

/// G-3453: the gate ended well and left no JUnit.
#[test]
fn missing_results_give_no_verdict() {
    let c = case(GREEN, &[("gate.sh", "exit 0\n")]);
    let gate = judge(&c);
    assert!(
        matches!(&gate, Puerta::Tope(d) if d.contains(relay_gate::cola_reintento::SIN_RESULTADOS)),
        "{gate:?}"
    );
}

/// Code that does not compile leaves no JUnit either, and is red.
#[test]
fn a_compile_failure_is_red() {
    let c = case(
        GREEN,
        &[(
            "gate.sh",
            "echo 'error[E0425]: cannot find value'; exit 101\n",
        )],
    );
    let gate = judge(&c);
    assert!(matches!(gate, Puerta::Rojo(_)), "{gate:?}");
}

#[test]
fn a_failing_test_is_red_and_main_s_own_red_lets_the_pr_in() {
    let own = case(GREEN, &[("gate.sh", RED)]);
    let gate = judge(&own);
    assert!(matches!(gate, Puerta::Rojo(_)), "{gate:?}");
    let inherited = case(RED, &[]);
    assert_eq!(judge(&inherited), Puerta::Verde);
}

/// A tree the gate refuses before any test is refused again every time: it
/// goes back to its author, never to the queue.
#[test]
fn a_refused_tree_is_red() {
    let gate_key = case(
        GREEN,
        &[(
            ".agent-relay/proyecto.toml",
            "gate = \"true\"\njunit = \"r/a.xml\"\n",
        )],
    );
    let gate = judge(&gate_key);
    assert!(matches!(gate, Puerta::Rojo(_)), "{gate:?}");
    let unreadable = case(GREEN, &[(".agent-relay/proyecto.toml", "gate = [\n")]);
    let gate = judge(&unreadable);
    assert!(matches!(gate, Puerta::Rojo(_)), "{gate:?}");
}
