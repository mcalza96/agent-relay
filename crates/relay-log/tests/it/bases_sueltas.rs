//! T1D-BASES-SUELTAS: stray databases stay uncreated (fail-closed roots).
//!
//! The event database lives only under `<gestion>/inbox`; opening it with a
//! git checkout (or any folder without inbox markers) fails naming the root
//! and creates nothing. A gestion root resolves down to its inbox.
#![allow(clippy::expect_used)]

use relay_log::{conectar, ruta_db};

/// A directory shaped like a git checkout (`.git` present).
fn checkout() -> tempfile::TempDir {
    let dir = tempfile::Builder::new()
        .prefix("bases-checkout-")
        .tempdir()
        .expect("tempdir");
    std::fs::create_dir_all(dir.path().join(".git")).expect("git marker");
    dir
}

/// Criterion 1: opening eventos.db with a git-checkout root (or a gestion
/// root) fails naming the root, and no file is created.
#[test]
fn checkout_root_opens_no_database() {
    let dir = checkout();
    let root = dir.path();
    let ruta = ruta_db(root);
    let error = conectar(&ruta).expect_err("a checkout root must not open");
    assert!(
        error.to_string().contains(&root.display().to_string()),
        "the error names the root: {error}"
    );
    assert!(!ruta.exists(), "no database file is created");
    assert!(!root.join(".relay").exists(), "no scratch dir is created");

    let gestion = tempfile::Builder::new()
        .prefix("bases-gestion-")
        .tempdir()
        .expect("tempdir");
    std::fs::create_dir_all(gestion.path().join("inbox")).expect("inbox dir");
    let stray = ruta_db(gestion.path());
    let error = conectar(&stray).expect_err("a gestion root must not open");
    assert!(
        error
            .to_string()
            .contains(&gestion.path().display().to_string()),
        "the error names the root: {error}"
    );
    assert!(!stray.exists(), "no database file is created");
}

/// Criterion 3 (parametrized): a gestion root resolves to its inbox, while an
/// inbox root and a checkout root resolve to themselves (the checkout then
/// fails closed at open time).
#[test]
fn gestion_root_resolves_to_its_inbox() {
    let gestion = tempfile::Builder::new()
        .prefix("bases-gestion-")
        .tempdir()
        .expect("tempdir");
    std::fs::create_dir_all(gestion.path().join("inbox")).expect("inbox dir");
    assert_eq!(
        relay_core::inbox::resolve_inbox(gestion.path()),
        gestion.path().join("inbox"),
        "a gestion root resolves down, never to <gestion>/.relay"
    );

    let inbox = tempfile::Builder::new()
        .prefix("bases-inbox-")
        .tempdir()
        .expect("tempdir");
    std::fs::create_dir_all(inbox.path().join(".lanzar")).expect("launch dir");
    assert_eq!(
        relay_core::inbox::resolve_inbox(inbox.path()),
        inbox.path().to_path_buf(),
        "an inbox root resolves to itself"
    );

    let git = checkout();
    assert_eq!(
        relay_core::inbox::resolve_inbox(git.path()),
        git.path().to_path_buf(),
        "a checkout root is left alone so the open fails closed"
    );
    let error = conectar(&ruta_db(git.path())).expect_err("a checkout root must not open");
    assert!(
        error
            .to_string()
            .contains(&git.path().display().to_string()),
        "the error names the root: {error}"
    );
}

/// 2026-12-09: a stray `<gestion>/inbox/inbox` made every later send resolve
/// into it. An inbox never resolves into an `inbox/` child, and an inbox
/// nested in an inbox opens no database.
#[test]
fn an_inbox_never_resolves_into_a_nested_inbox() {
    let gestion = tempfile::Builder::new()
        .prefix("bases-gestion-")
        .tempdir()
        .expect("tempdir");
    let inbox = gestion.path().join("inbox");
    let anidado = inbox.join("inbox");
    std::fs::create_dir_all(&anidado).expect("nested inbox");
    assert_eq!(relay_core::inbox::resolve_inbox(&inbox), inbox);
    assert_eq!(relay_core::inbox::resolve_inbox(gestion.path()), inbox);
    let stray = ruta_db(&anidado);
    assert!(conectar(&stray).is_err(), "a nested inbox must not open");
    assert!(!stray.exists(), "no database file is created");
}
