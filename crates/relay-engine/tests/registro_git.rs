//! Git facts of `registrar-pr` and the BORRA-PYTHON net. Replaces the
//! Python tests of `_previa_fusion`, `_ancestor` and `_exigir_neto_python`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::registro_git::{ancestro, exigir_neto_python, previa_fusion};
use relay_git::arbol::GitCli;
use serde_json::json;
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

fn commit(repo: &Path, archivo: &str, texto: &str) -> String {
    let ruta = repo.join(archivo);
    std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
    std::fs::write(ruta, texto).unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-qm", archivo]);
    git(repo, &["rev-parse", "HEAD"])
}

fn repo() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q", "-b", "main"]);
    git(d.path(), &["config", "user.email", "t@t"]);
    git(d.path(), &["config", "user.name", "t"]);
    d
}

#[test]
fn ancestry_and_the_merge_precheck_name_the_conflict() {
    let d = repo();
    let p = d.path();
    let base = commit(p, "a.txt", "uno\n");
    git(p, &["checkout", "-qb", "pr"]);
    let head = commit(p, "a.txt", "pr\n");
    git(p, &["checkout", "-q", "main"]);
    assert!(ancestro(&GitCli, p, &base, &head).unwrap());
    let main = commit(p, "a.txt", "main\n");
    assert!(!ancestro(&GitCli, p, &main, &head).unwrap());
    assert!(ancestro(&GitCli, p, "0000000", &head).is_err());
    assert_eq!(
        previa_fusion(&GitCli, p, &main, &head).unwrap(),
        (false, vec!["a.txt".to_string()])
    );
    git(p, &["checkout", "-qb", "limpia", &base]);
    let limpia = commit(p, "b.txt", "otro\n");
    assert_eq!(
        previa_fusion(&GitCli, p, &main, &limpia).unwrap(),
        (true, vec![])
    );
}

#[test]
fn only_an_epic_rust_ticket_must_shrink_python() {
    let d = repo();
    let p = d.path();
    let g = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(g.path().join("epic-rust/tickets")).unwrap();
    std::fs::create_dir_all(g.path().join("epic-x/tickets")).unwrap();
    std::fs::write(g.path().join("epic-rust/tickets/R-1.md"), "# R-1\n").unwrap();
    std::fs::write(
        g.path().join("epic-x/tickets/B-1.md"),
        "# B-1\nclase: bug\n",
    )
    .unwrap();
    std::fs::write(g.path().join("epic-x/tickets/M-1.md"), "# M-1\n").unwrap();
    let main = commit(p, "scripts/x.py", "a = 1\nb = 2\n");
    let crece = commit(p, "scripts/y.py", "c = 3\n");
    let entry = |t: &str| json!({"ticket": t, "gestion": g.path()});
    let e = exigir_neto_python(&GitCli, &entry("R-1"), p, &main, &crece).unwrap_err();
    assert!(e.contains("Python de código neto +1 líneas; D-228"), "{e}");
    // D-229 retired (owner, 2026-12-08): a bug fix may grow Python.
    assert!(exigir_neto_python(&GitCli, &entry("B-1"), p, &main, &crece).is_ok());
    assert!(exigir_neto_python(&GitCli, &entry("M-1"), p, &main, &crece).is_ok());
    let achica = commit(p, "scripts/x.py", "a = 1\n");
    assert!(exigir_neto_python(&GitCli, &entry("R-1"), p, &crece, &achica).is_ok());
}

#[test]
fn the_d41_gate_reads_port_and_adapters_from_git() {
    use relay_engine::capacidades_harness::{
        cambia_matriz, es_de_adapter, exigir_capacidades_harness,
    };
    assert!(es_de_adapter("scripts/harness.py") && es_de_adapter("adapters/x/harness.py"));
    assert!(!es_de_adapter("adapters/x/y/harness.py") && !es_de_adapter("scripts/otro.py"));
    for r in ",adapters//harness.py,adapters/x/harness.py/,/adapters/x/harness.py".split(',') {
        assert!(!es_de_adapter(r) && !es_de_adapter(&format!("o{r}")), "{r}");
    }
    let d = repo();
    let p = d.path();
    let puerto = "def exigir_capacidades_nuevas(): pass\nBASICA = \"basica\"\nCONOCIDAS = frozenset({BASICA})\n";
    commit(p, "scripts/harness.py", puerto);
    let base = commit(
        p,
        "adapters/x/harness.py",
        "CAPACIDADES = puerto.matriz({}, \"ev\")\n",
    );
    let nuevo = format!("{puerto}NUEVA = \"nueva\"\nCONOCIDAS = frozenset({{BASICA, NUEVA}})\n");
    commit(p, "scripts/harness.py", &nuevo);
    let head = commit(
        p,
        "adapters/x/harness.py",
        "CAPACIDADES = puerto.matriz({puerto.NUEVA: \"T\"}, \"ev\")\n",
    );
    assert!(cambia_matriz(&GitCli, p, &base, &head).unwrap());
    let e = exigir_capacidades_harness(&GitCli, p, &base, &head).unwrap_err();
    assert!(e.contains("x: nueva"), "{e}");
    let ok = commit(
        p,
        "adapters/x/harness.py",
        "CAPACIDADES = puerto.matriz({}, \"ev\")\n",
    );
    assert!(exigir_capacidades_harness(&GitCli, p, &base, &ok).is_ok());
}

#[test]
fn the_owner_ok_needs_the_phrase_and_a_citation() {
    use relay_engine::registro_rojo::ok_dueno;
    assert!(ok_dueno("OK del dueño M-12: limpieza"));
    assert!(ok_dueno("ok  DEL\tDueño, ver m-3"));
    assert!(!ok_dueno("OK del dueño sin cita"));
    assert!(!ok_dueno("OK-del-dueño M-1"));
    assert!(!ok_dueno("OK del dueñoX M-1"));
    assert!(!ok_dueno("OK del dueño XM-1"));
}

#[test]
fn an_inherited_exception_needs_the_owner_and_the_same_merge() {
    use relay_engine::registro_rojo::sin_rojo_vigente;
    let d = repo();
    let p = d.path();
    let main = commit(p, "a.txt", "uno\n");
    git(p, &["checkout", "-qb", "pr"]);
    let viejo = commit(p, "b.txt", "pr\n");
    git(p, &["checkout", "-qb", "otra", &main]);
    let nuevo = commit(p, "b.txt", "pr\n");
    let data = |m: &str, rojo: Option<&str>| json!({"sin_rojo": m, "pr_head": viejo, "rojo": rojo.map(|h| json!({"head": h}))});
    let motivo = "OK del dueño M-9: flaky";
    assert_eq!(
        sin_rojo_vigente(&GitCli, p, &data(motivo, None), &main, &nuevo).as_deref(),
        Some(motivo)
    );
    assert!(sin_rojo_vigente(&GitCli, p, &data("sin cita", None), &main, &nuevo).is_none());
    assert!(sin_rojo_vigente(&GitCli, p, &data(motivo, Some(&viejo)), &main, &nuevo).is_none());
    let distinto = commit(p, "b.txt", "otro\n");
    assert!(sin_rojo_vigente(&GitCli, p, &data(motivo, None), &main, &distinto).is_none());
    // The automatic "tests only" head is not an owner exception: never inherited.
    assert!(sin_rojo_vigente(
        &GitCli,
        p,
        &data(relay_rules::red::SOLO_TESTS, None),
        &main,
        &nuevo
    )
    .is_none());
    // No recorded PR head: nothing to compare the merge against.
    let sin_head = json!({"sin_rojo": motivo, "pr_head": null});
    assert!(sin_rojo_vigente(&GitCli, p, &sin_head, &main, &nuevo).is_none());
}

#[test]
fn a_failing_git_never_inherits_the_exception() {
    use relay_engine::registro_rojo::sin_rojo_vigente;
    use relay_git::arbol::FalsoGit;
    let data = json!({"sin_rojo": "OK del dueño M-9: flaky", "pr_head": "f".repeat(40)});
    // `FalsoGit` with no scripted answers fails every command, like a broken repo.
    let roto = FalsoGit::default();
    assert!(sin_rojo_vigente(
        &roto,
        Path::new("."),
        &data,
        &"c".repeat(40),
        &"d".repeat(40)
    )
    .is_none());
}
