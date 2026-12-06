//! RUST-60: delivery content rules over scripted git and a temp gestion.
//!
//! Replace the Python tests of `_sin_copias_de_gestion`, `_reporte_cita` and
//! `_files_vs_decisiones` (copia por hash, merge-base, glob, long decisions).

use relay_engine::delivery_check::{
    changed, files_vs_decisions, named, no_gestion_copies, op_check_delivery, report_cites, rules,
    section, Delivery,
};
use relay_git::arbol::FalsoGit;
use std::path::Path;

const SHA: &str = "abcdef1234567890abcdef1234567890abcdef12";

fn gestion(report: Option<&str>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tmp: {e}"));
    let epic = dir.path().join("epic-x");
    let write = |rel: &str, text: &str| {
        let path = epic.join(rel);
        std::fs::create_dir_all(path.parent().unwrap_or(&epic))
            .unwrap_or_else(|e| panic!("mkdir: {e}"));
        std::fs::write(path, text).unwrap_or_else(|e| panic!("write: {e}"));
    };
    write("tickets/T-1.md", "# T-1\n\n## Files\n\n- `src/a.py`\n");
    if let Some(text) = report {
        write("reports/T-1.md", text);
    }
    dir
}

fn delivery<'a>(gestion: &'a Path, declared: &[&str]) -> Delivery<'a> {
    Delivery {
        project: Path::new("/repo"),
        gestion,
        base: "base",
        sha: SHA,
        ticket: Some("T-1"),
        declared: declared.iter().map(|s| (*s).to_string()).collect(),
    }
}

fn paths(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn a_report_without_sha_or_decisions_is_refused() {
    let g = gestion(Some("SHA abcdef12\n"));
    let err = report_cites(&delivery(g.path(), &[]))
        .err()
        .unwrap_or_default();
    assert!(err.contains("## Decisiones fuera del ticket"), "{err}");
    let g = gestion(Some("## Decisiones fuera del ticket\nNinguna\n"));
    let err = report_cites(&delivery(g.path(), &[]))
        .err()
        .unwrap_or_default();
    assert!(err.contains("no cita el SHA entregado abcdef12"), "{err}");
    let g = gestion(None);
    let err = report_cites(&delivery(g.path(), &[]))
        .err()
        .unwrap_or_default();
    assert!(err.contains("falta el reporte"), "{err}");
    let g = gestion(Some("abcdef12\n## Decisiones fuera del ticket\nNinguna\n"));
    assert_eq!(report_cites(&delivery(g.path(), &[])), Ok(()));
}

#[test]
fn outside_files_only_what_the_decisions_name_passes() {
    let g = gestion(Some("abcdef12\n## Decisiones fuera del ticket\nToqué `src/b.py` y docs/c.md por la ruta.\n## Otra\n"));
    let changed = paths(&["src/a.py", "src/b.py", "docs/c.md", "src/d.py"]);
    assert_eq!(
        files_vs_decisions(&delivery(g.path(), &["src/a.py"]), &changed),
        Err("el diff trae rutas fuera de Files sin nombrar en `## Decisiones fuera del ticket`: src/d.py".to_string())
    );
    assert_eq!(
        files_vs_decisions(&delivery(g.path(), &[]), &changed),
        Ok(()),
        "no Files: nothing to compare"
    );
}

#[test]
fn a_glob_in_files_covers_a_crate_rename() {
    let g = gestion(Some("abcdef12\n## Decisiones fuera del ticket\nNinguna\n"));
    let changed = paths(&["crates/relay-new/src/lib.rs", "crates/relay-new/Cargo.toml"]);
    assert_eq!(
        files_vs_decisions(&delivery(g.path(), &["crates/relay-new/**"]), &changed),
        Ok(())
    );
}

#[test]
fn long_decisions_are_not_cut() {
    let many: Vec<String> = (0..40).map(|i| format!("`scripts/mod_{i}.py`")).collect();
    let text = format!("## Decisiones fuera del ticket\n{}\n", many.join(", "));
    let body = section(&text, "Decisiones fuera del ticket").unwrap_or_default();
    assert!(body.len() > 600, "{}", body.len());
    assert_eq!(named(&body).len(), 40);
}

#[test]
fn the_diff_is_three_dots_over_main_else_the_base() {
    let g = gestion(None);
    let d = delivery(g.path(), &[]);
    let git = FalsoGit::default().con(
        &format!("diff --name-only origin/main...{SHA}"),
        Ok("own.py\n"),
    );
    assert_eq!(
        changed(&git, &d),
        paths(&["own.py"]),
        "what came from main does not count"
    );
    let git = FalsoGit::default().con(
        &format!("diff --name-only base {SHA}"),
        Ok("entrado-0\nown.py"),
    );
    assert_eq!(
        changed(&git, &d),
        paths(&["entrado-0", "own.py"]),
        "without a merge-base, the request base"
    );
}

#[test]
fn a_copy_is_the_same_path_with_the_same_blob() {
    let g = gestion(None);
    std::fs::write(g.path().join("notes.md"), "x").unwrap_or_else(|e| panic!("write: {e}"));
    let real = g
        .path()
        .canonicalize()
        .unwrap_or_else(|_| g.path().to_path_buf());
    let local = format!("hash-object {}", real.join("notes.md").display());
    let d = delivery(g.path(), &[]);
    let changed = paths(&["notes.md", "src/a.py"]);
    let same = FalsoGit::default()
        .con(
            &format!("ls-tree --object-only {SHA} -- notes.md"),
            Ok("blob1"),
        )
        .con(&local, Ok("blob1"));
    let err = no_gestion_copies(&same, &d, &changed)
        .err()
        .unwrap_or_default();
    assert!(
        err.contains("copias de archivos de gestión: notes.md"),
        "{err}"
    );
    let other = FalsoGit::default()
        .con(
            &format!("ls-tree --object-only {SHA} -- notes.md"),
            Ok("blob2"),
        )
        .con(&local, Ok("blob1"));
    assert_eq!(
        no_gestion_copies(&other, &d, &changed),
        Ok(()),
        "different blob"
    );
    let gone = FalsoGit::default()
        .con(&format!("ls-tree --object-only {SHA} -- notes.md"), Ok(""))
        .con(&local, Ok("blob1"));
    assert_eq!(
        no_gestion_copies(&gone, &d, &changed),
        Ok(()),
        "deleted in the branch"
    );
}

#[test]
fn every_rule_reports_at_once_and_the_op_needs_its_fields() {
    let g = gestion(None);
    let git = FalsoGit::default().con(
        &format!("diff --name-only origin/main...{SHA}"),
        Ok("src/a.py\nsrc/z.py"),
    );
    let errors = rules(&git, &delivery(g.path(), &["src/a.py"]));
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(op_check_delivery(&serde_json::json!({"project": "/x"})).is_err());
}
