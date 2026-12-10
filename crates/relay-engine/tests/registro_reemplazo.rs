//! `Replacement:` check of `registrar-pr` (REEMPLAZO-CHEQUEO-NATIVO),
//! one test per criterion, over a real git repo.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::registro_reemplazo::exigir_reemplazos;
use relay_git::arbol::GitCli;
use std::path::Path;
use std::process::Command;

fn git(repo: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn put(repo: &Path, file: &str, text: &str) {
    let p = repo.join(file);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// `(tmp, base, head)`: head deletes Python test `test_b` and adds a Rust
/// test `nueva` (with `rust_lines` filler lines) in `crates/relay-x/tests/d.rs`.
fn caso(rust_lines: usize, rust_src: Option<&str>) -> (tempfile::TempDir, String, String) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    git(p, &["init", "-q", "-b", "main"]);
    git(p, &["config", "user.email", "t@t"]);
    git(p, &["config", "user.name", "t"]);
    let py: String = (0..10).map(|i| format!("    x{i} = 1\n")).collect();
    put(
        p,
        "scripts/tests/t.py",
        &format!("def test_a():\n    pass\ndef test_b():\n{py}"),
    );
    git(p, &["add", "."]);
    git(p, &["commit", "-qm", "base"]);
    let base = git(p, &["rev-parse", "HEAD"]);
    git(p, &["checkout", "-qb", "pr"]);
    put(p, "scripts/tests/t.py", "def test_a():\n    pass\n");
    let filler = "// x\n".repeat(rust_lines);
    let src = rust_src.map_or_else(
        || format!("#[test]\nfn nueva() {{\n    // test_b\n}}\n{filler}"),
        str::to_string,
    );
    put(p, "crates/relay-x/tests/d.rs", &src);
    git(p, &["add", "."]);
    git(p, &["commit", "-qm", "head"]);
    let head = git(p, &["rev-parse", "HEAD"]);
    (d, base, head)
}

fn run(c: &(tempfile::TempDir, String, String), body: &str) -> Result<(), String> {
    exigir_reemplazos(&GitCli, c.0.path(), &c.1, &c.2, body)
}

const OK: &str = "Replacement: crates/relay-x/tests/d.rs::nueva";

#[test]
fn a_malformed_replacement_line_is_fatal_and_quoted() {
    let c = caso(0, None);
    for mala in [
        "Replacement: relay-x/tests/d.rs::nueva",
        "Replacement: crates/relay-x/tests/d.rs",
        "Replacement: crates/relay-x/tests/d.rs::nueva (see above)",
    ] {
        let e = run(&c, mala).unwrap_err();
        assert!(e.contains(mala), "{e}");
    }
    assert!(run(&c, OK).is_ok());
}

#[test]
fn a_missing_test_in_an_existing_file_is_fatal_and_named() {
    let c = caso(0, Some("// fn nueva(\nfn nueva() {}\n"));
    let e = run(&c, OK).unwrap_err();
    assert!(e.contains("relay-x::d::nueva"), "{e}");
}

/// Adds `lines` production Python lines on top of the case head.
fn crecer_python(c: &mut (tempfile::TempDir, String, String), lines: usize) {
    let p = c.0.path();
    put(p, "scripts/x.py", &"x = 1\n".repeat(lines));
    git(p, &["add", "."]);
    git(p, &["commit", "-qm", "grow"]);
    c.2 = git(p, &["rev-parse", "HEAD"]);
}

#[test]
fn more_rust_than_deleted_python_passes() {
    let c = caso(500, None);
    assert!(run(&c, OK).is_ok());
}

#[test]
fn growing_production_python_passes_without_an_exception() {
    // Owner 2026-12-10: the net-Python cap is gone; growth needs no `Excepción:`.
    let mut c = caso(0, None);
    crecer_python(&mut c, 5);
    assert!(run(&c, OK).is_ok());
}

#[test]
fn a_deleted_python_test_without_replacement_is_fatal() {
    let c = caso(0, Some("#[test]\nfn nueva() {}\n"));
    let e = run(&c, OK).unwrap_err();
    assert!(e.contains("test_b"), "{e}");
}
