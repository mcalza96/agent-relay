//! RUST-60: delivery content rules over scripted git and a temp gestion.
//!
//! Replace the Python tests of `_sin_copias_de_gestion`, `_reporte_cita` and
//! `_files_vs_decisiones` (copia por hash, merge-base, glob, long decisions).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_engine::delivery_check::{
    changed, estimate_notice, named, no_gestion_copies, off_estimate_paths, op_check_delivery,
    report_cites, rules, section, Delivery,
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

// Replacement for the deleted Python
// `EntregarVsFilesTest.test_ruta_fuera_de_files_sin_nombrar_se_rechaza`
// (scripts/tests/test_files_estimacion.py): off-estimate unnamed paths no
// longer block delivery; they surface as the owning PM's notice instead
// (criterion 1 of FILES-SOLO-SOLAPE).
#[test]
fn outside_files_unnamed_only_notifies_never_blocks() {
    let g = gestion(Some("abcdef12\n## Decisiones fuera del ticket\nToqué `src/b.py` y docs/c.md por la ruta.\n## Otra\n"));
    let changed = paths(&["src/a.py", "src/b.py", "docs/c.md", "src/d.py"]);
    assert_eq!(
        off_estimate_paths(&delivery(g.path(), &["src/a.py"]), &changed),
        vec!["src/d.py".to_string()]
    );
    assert_eq!(
        estimate_notice(&delivery(g.path(), &["src/a.py"]), &changed),
        Some(
            "Files estimate note: paths outside Files not named in \
             `## Decisiones fuera del ticket`: src/d.py"
                .to_string()
        )
    );
    assert_eq!(
        off_estimate_paths(&delivery(g.path(), &[]), &changed),
        Vec::<String>::new(),
        "no Files: nothing to compare"
    );
    assert_eq!(estimate_notice(&delivery(g.path(), &[]), &changed), None);
}

#[test]
fn a_glob_in_files_covers_a_crate_rename() {
    let g = gestion(Some("abcdef12\n## Decisiones fuera del ticket\nNinguna\n"));
    let changed = paths(&["crates/relay-new/src/lib.rs", "crates/relay-new/Cargo.toml"]);
    assert_eq!(
        off_estimate_paths(&delivery(g.path(), &["crates/relay-new/**"]), &changed),
        Vec::<String>::new()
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
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(op_check_delivery(&serde_json::json!({"project": "/x"})).is_err());
}

#[test]
fn off_estimate_paths_alone_never_fail_the_rules() {
    let g = gestion(Some("abcdef12\n## Decisiones fuera del ticket\nNinguna\n"));
    let git = FalsoGit::default().con(
        &format!("diff --name-only origin/main...{SHA}"),
        Ok("src/a.py\nsrc/z.py"),
    );
    assert_eq!(
        rules(&git, &delivery(g.path(), &["src/a.py"])),
        Vec::<String>::new(),
        "the unnamed off-estimate path only notifies"
    );
}

// DELIVER-NATIVE-UNBLOCK C3: `gate_reglas` past the tope is a timeout, not
// a red; a unittest red refuses naming `modulo.test`.
#[test]
fn rules_timeout_is_queued_not_rejected_and_red_names_its_tests() {
    use relay_engine::delivery_check::op_reglas;
    use std::process::Command;
    let run = |dir: &Path, args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("app");
    std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
    run(&app, &["init", "-q", "-b", "main"]);
    run(&app, &["config", "user.email", "t@t"]);
    run(&app, &["config", "user.name", "t"]);
    std::fs::write(app.join("a.txt"), "a\n").unwrap();
    run(&app, &["add", "."]);
    run(&app, &["commit", "-qm", "base"]);
    let head = run(&app, &["rev-parse", "HEAD"]);
    let toml = |reglas: &str, tope: &str| {
        std::fs::write(
            app.join(".agent-relay/proyecto.toml"),
            format!("gate_reglas = \"{reglas}\"\n[topes]\nreglas_entrega_s = {tope}\n"),
        )
        .unwrap();
    };
    let payload = |dir: &std::path::Path| serde_json::json!({"project": app, "base": head, "sha": head, "directory": dir});
    toml("exit 0", "30");
    let verde = op_reglas(&payload(&app)).unwrap();
    assert_eq!(verde["ok"], serde_json::json!(true), "{verde}");
    toml(
        "printf 'FAIL: test_x (mod.y)\\nFAILED (failures=1)\\n'; exit 1",
        "30",
    );
    let rojo = op_reglas(&payload(&app)).unwrap();
    assert_eq!(rojo["ok"], serde_json::json!(false), "{rojo}");
    assert!(rojo["timeout"].is_null(), "{rojo}");
    assert!(
        rojo["refusal"].as_str().unwrap().contains("reglas en rojo"),
        "{rojo}"
    );
    assert_eq!(
        rojo["fallos"],
        serde_json::json!(["mod.y.test_x"]),
        "{rojo}"
    );
    toml("sleep 30", "0.2");
    let lento = op_reglas(&payload(&app)).unwrap();
    assert_eq!(lento["ok"], serde_json::json!(false), "{lento}");
    assert_eq!(lento["timeout"], serde_json::json!(true), "{lento}");
    assert!(lento.get("refusal").is_none(), "{lento}");
}

// DELIVER-NATIVE-UNBLOCK C1: boundary violations already on main pass and
// the receipt lists them as `inherited`; one extra violation rejects.
#[test]
fn boundary_subset_of_main_passes_as_inherited() {
    use relay_engine::delivery_check::op_boundary;
    let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let base = v(&[
        "violación sin deuda R scripts/a.py:d",
        "entrada muerta R scripts/b.py:d",
    ]);
    let respuesta = op_boundary(&serde_json::json!({"violaciones": base, "base": base}))
        .unwrap_or_else(|e| panic!("op: {e}"));
    assert_eq!(respuesta["nuevas"], serde_json::json!([]), "{respuesta}");
    assert_eq!(
        respuesta["inherited"],
        serde_json::json!([
            "violación sin deuda R scripts/a.py:d",
            "entrada muerta R scripts/b.py:d"
        ]),
        "{respuesta}"
    );
    let mas = [base.clone(), v(&["violación sin deuda R scripts/c.py:d"])].concat();
    let respuesta = op_boundary(&serde_json::json!({"violaciones": mas, "base": base}))
        .unwrap_or_else(|e| panic!("op: {e}"));
    assert_eq!(
        respuesta["nuevas"],
        serde_json::json!(["violación sin deuda R scripts/c.py:d"]),
        "{respuesta}"
    );
    assert!(op_boundary(&serde_json::json!({"violaciones": base})).is_err());
}

// DELIVER-NATIVE-UNBLOCK C6: a failing quick phase rejects at once with its
// output; a project with only plain-string phases runs nothing early.
#[test]
fn quick_red_rejects_at_once_and_plain_strings_run_nothing() {
    use relay_engine::delivery_check::op_quick;
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("app");
    std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
    let toml = |entrega: &str| {
        std::fs::write(
            app.join(".agent-relay/proyecto.toml"),
            format!("gate_entrega = {entrega}\n"),
        )
        .unwrap();
    };
    let payload = || serde_json::json!({"project": app, "directory": app});
    toml(r#"[{cmd = "printf 'detalle-rojo\\n'; exit 1", quick = true}, "exit 0"]"#);
    let rojo = op_quick(&payload()).unwrap();
    assert_eq!(rojo["ok"], serde_json::json!(false), "{rojo}");
    assert!(
        rojo["output"].as_str().unwrap().contains("detalle-rojo"),
        "{rojo}"
    );
    assert_eq!(rojo["timeout"], serde_json::json!(false), "{rojo}");
    assert!(rojo["phase"].as_str().unwrap().contains("printf"), "{rojo}");
    toml(r#"[{cmd = "exit 0", quick = true}]"#);
    let verde = op_quick(&payload()).unwrap();
    assert_eq!(verde["ok"], serde_json::json!(true), "{verde}");
    toml(r#""exit 0""#);
    let nada = op_quick(&payload()).unwrap();
    assert_eq!(
        nada,
        serde_json::json!({"ok": true, "output": ""}),
        "{nada}"
    );
}
