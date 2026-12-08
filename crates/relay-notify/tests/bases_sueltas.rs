//! T1D-BASES-SUELTAS: outbox opens fail closed outside an inbox root.
//!
//! Every outbox lives under `<gestion>/inbox`; opening one with a git
//! checkout root fails naming the root and creates nothing, while a fresh
//! inbox still provisions on first use.
#![allow(clippy::expect_used)]

use relay_notify::Outbox;

/// Criterion 2: opening an outbox with a git-checkout root (or a gestion
/// root) fails naming the root, and no file is created.
#[test]
fn checkout_root_opens_no_outbox() {
    let dir = tempfile::Builder::new()
        .prefix("bases-checkout-")
        .tempdir()
        .expect("tempdir");
    std::fs::create_dir_all(dir.path().join(".git")).expect("git marker");
    let root = dir.path();
    let error = match Outbox::open(root, "PM-rust") {
        Ok(_) => panic!("a checkout root must not open"),
        Err(error) => error,
    };
    assert!(
        error.to_string().contains(&root.display().to_string()),
        "the error names the root: {error}"
    );
    assert!(!root.join(".relay").exists(), "no scratch dir is created");

    let gestion = tempfile::Builder::new()
        .prefix("bases-gestion-")
        .tempdir()
        .expect("tempdir");
    std::fs::create_dir_all(gestion.path().join("inbox")).expect("inbox dir");
    let error = match Outbox::open(gestion.path(), "PM-rust") {
        Ok(_) => panic!("a gestion root must not open"),
        Err(error) => error,
    };
    assert!(
        error
            .to_string()
            .contains(&gestion.path().display().to_string()),
        "the error names the root: {error}"
    );
    assert!(
        !gestion.path().join(".relay").exists(),
        "no scratch dir is created"
    );

    // A fresh inbox still provisions: empty means "nothing proves otherwise".
    let fresh = tempfile::Builder::new()
        .prefix("bases-fresh-")
        .tempdir()
        .expect("tempdir");
    Outbox::open(fresh.path(), "PM-rust").expect("a fresh inbox provisions");
    assert!(
        fresh
            .path()
            .join(".relay")
            .join("PM-rust.avisos.db")
            .is_file(),
        "the outbox is created under the inbox root"
    );
}
