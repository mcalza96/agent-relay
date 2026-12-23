//! The gate reads its config from the tree it judges, and a changed gate
//! key needs the `candados-ok` seal (GATE-CONFIG-DE-F).
//!
//! A PR that adds `junit` and its gate command is judged by them at merge
//! (F), not by main's checkout — but without the seal the merge refuses
//! naming the changed keys. A PR that touches no gate key merges as before.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_gate::delivery::{
    claves_gate_cambiadas, deliver, full, rechazo_candado, rechazo_candado_gate,
    rechazo_candado_pr, FullRequest, Lote, Outcome, Request, NO_JUNIT,
};
use relay_git::arbol::GitCli;
use serde_json::Value;
use std::path::{Path, PathBuf};

const PASS: &str = r#"<testsuite tests="2" failures="0" errors="0"><testcase classname="m" name="a"/><testcase classname="m" name="b"/></testsuite>"#;

use relay_core::testkit::git::run as git;

/// Main `main_config` committed; returns (root, gestion, project, main).
fn repo(main_config: &str) -> (tempfile::TempDir, tempfile::TempDir, PathBuf, String) {
    let root = tempfile::tempdir().unwrap();
    let gestion = tempfile::tempdir().unwrap();
    let p = root.path().join("app");
    std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(p.join("fx")).unwrap();
    git(&p, &["init", "-q", "-b", "main"]);
    git(&p, &["config", "user.email", "t@t"]);
    git(&p, &["config", "user.name", "t"]);
    std::fs::write(p.join(".agent-relay/proyecto.toml"), main_config).unwrap();
    relay_gate::arbol_generado::escribir_vigente(&p).unwrap();
    std::fs::write(p.join("fx/pass.xml"), PASS).unwrap();
    git(&p, &["add", "."]);
    git(&p, &["commit", "-q", "-m", "base"]);
    let main = git(&p, &["rev-parse", "HEAD"]);
    (root, gestion, p, main)
}

/// A `dev` branch that rewrites the config and regenerates the tree, then
/// F merges it over main; the checkout goes back to plain main (its config
/// has no trace of the PR). Returns (pr_head, F).
fn pr_con_config(p: &Path, pr_config: &str) -> (String, String) {
    git(p, &["checkout", "-q", "-b", "dev"]);
    std::fs::write(p.join(".agent-relay/proyecto.toml"), pr_config).unwrap();
    relay_gate::arbol_generado::escribir_vigente(p).unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-q", "-m", "pr"]);
    let head = git(p, &["rev-parse", "HEAD"]);
    git(p, &["checkout", "-q", "main"]);
    let main_sha = git(p, &["rev-parse", "HEAD"]);
    git(p, &["merge", "-q", "--no-ff", "-m", "F", "dev"]);
    let f = git(p, &["rev-parse", "HEAD"]);
    // Detached at the pre-merge main: the checkout on disk is main's config.
    git(p, &["checkout", "-q", &main_sha]);
    (head, f)
}

fn full_req(p: &Path, gestion: &Path, head: &str, candados_ok: Option<&str>) -> FullRequest {
    FullRequest {
        project: p.to_path_buf(),
        gestion: gestion.to_path_buf(),
        head: head.to_string(),
        stage: Some("mergear".to_string()),
        class: "mejora".to_string(),
        candados_ok: candados_ok.map(str::to_string),
        ..FullRequest::default()
    }
}

fn book(gestion: &Path) -> Vec<Value> {
    relay_log::gate::rows_for(gestion)
}

/// Criterion: a PR that adds `junit` and its command — without the seal
/// the merge refuses naming `junit`; with `candados-ok` over the head the
/// full gate passes reading the junit of F (main's checkout declares none).
#[test]
fn a_gate_adding_pr_needs_the_seal_and_then_reads_its_junit_from_f() {
    let (r, g, p, _main) = repo("gate = \"true\"\n");
    let (_head, f) = pr_con_config(
        &p,
        "gate = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\njunit = \"r/a.xml\"\n",
    );
    // The checkout is plain main again: no junit anywhere on disk.
    let checkout = std::fs::read_to_string(p.join(".agent-relay/proyecto.toml")).unwrap();
    assert!(!checkout.contains("junit"), "the checkout stayed behind");

    let err = full(&full_req(&p, g.path(), &f, None), &GitCli, r.path())
        .unwrap_err()
        .to_string();
    assert!(err.contains("junit"), "the refusal names the key: {err}");
    assert!(err.contains("candados-ok"), "{err}");
    assert!(book(g.path()).is_empty(), "a refused merge runs nothing");

    let report = full(
        &full_req(&p, g.path(), &f, Some("owner OK M-1: gate declared")),
        &GitCli,
        r.path(),
    )
    .unwrap();
    assert_eq!(report.outcome, Outcome::Ok, "{}", report.output);
    let rows = book(g.path());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["tests"]["corridos"], 2, "the junit of F was read");
}

/// Criterion: a PR that touches no gate key keeps today's behaviour —
/// no seal needed, the full gate runs as before.
#[test]
fn a_pr_without_gate_keys_needs_no_seal() {
    let config = "gate = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\njunit = \"r/a.xml\"\n";
    let (r, g, p, _main) = repo(config);
    git(&p, &["checkout", "-q", "-b", "dev"]);
    std::fs::write(p.join("dev.txt"), "d\n").unwrap();
    git(&p, &["add", "."]);
    git(&p, &["commit", "-q", "-m", "pr"]);
    git(&p, &["checkout", "-q", "main"]);
    let main_sha = git(&p, &["rev-parse", "HEAD"]);
    git(&p, &["merge", "-q", "--no-ff", "-m", "F", "dev"]);
    let f = git(&p, &["rev-parse", "HEAD"]);
    git(&p, &["checkout", "-q", &main_sha]);
    let report = full(&full_req(&p, g.path(), &f, None), &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok, "{}", report.output);
    assert_eq!(book(g.path())[0]["tests"]["corridos"], 2);
}

/// A batch whose first PR changes `gate` is refused unless that very PR
/// carries the seal: the last PR's seal does not cover it.
#[test]
fn a_batch_needs_the_seal_of_the_pr_that_changes_the_gate() {
    let junit = "junit = \"r/a.xml\"\n";
    let (r, g, p, origen) = repo(&format!(
        "gate = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\n{junit}"
    ));
    let (pr1, f1) = pr_con_config(
        &p,
        &format!("gate = \"mkdir -p r && cp fx/pass.xml r/a.xml && true\"\n{junit}"),
    );
    git(&p, &["checkout", "-q", "-b", "pr2", &origen]);
    std::fs::write(p.join("dev.txt"), "d\n").unwrap();
    git(&p, &["add", "."]);
    git(&p, &["commit", "-q", "-m", "pr2"]);
    let pr2 = git(&p, &["rev-parse", "HEAD"]);
    git(&p, &["checkout", "-q", &f1]);
    git(&p, &["merge", "-q", "--no-ff", "-m", "F2", "pr2"]);
    let f2 = git(&p, &["rev-parse", "HEAD"]);
    git(&p, &["checkout", "-q", &origen]);
    let gate = |sealed: &str, last: Option<&str>| {
        let req = FullRequest {
            gate_base: Some(f1.clone()),
            lote: Some(Lote {
                origen: origen.clone(),
                sellos: [(sealed.to_string(), "owner OK M-1".to_string())].into(),
            }),
            ..full_req(&p, g.path(), &f2, last)
        };
        full(&req, &GitCli, r.path())
    };
    let err = gate(&pr2, Some("owner OK M-1")).unwrap_err().to_string();
    assert!(err.contains("gate config changed vs main (gate)"), "{err}");
    assert!(book(g.path()).is_empty(), "a refused batch runs nothing");
    let report = gate(&pr1, None).unwrap();
    assert_eq!(report.outcome, Outcome::Ok, "{}", report.output);
}

/// Delivery reads the config of the judged tree too: main declares no
/// junit, the PR tip declares it with its selection command.
#[test]
fn delivery_reads_the_junit_of_the_judged_tip() {
    let (r, g, p, main) = repo("gate_entrega = \"true\"\n");
    git(&p, &["update-ref", "refs/remotes/origin/main", &main]);
    git(&p, &["checkout", "-q", "-b", "dev"]);
    std::fs::write(
        p.join(".agent-relay/proyecto.toml"),
        "gate_entrega = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\njunit = \"r/a.xml\"\n",
    )
    .unwrap();
    relay_gate::arbol_generado::escribir_vigente(&p).unwrap();
    git(&p, &["add", "."]);
    git(&p, &["commit", "-q", "-m", "pr"]);
    let tip = git(&p, &["rev-parse", "HEAD"]);
    git(&p, &["checkout", "-q", "main"]);
    let req = Request {
        project: p.clone(),
        gestion: g.path().to_path_buf(),
        head: tip,
        class: "mejora".to_string(),
        ..Request::default()
    };
    let report = deliver(&req, &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok, "{}", report.output);
    assert_eq!(book(g.path())[0]["resultado"], "ok-incremental");
}

/// The «gate sin junit» error names the tree the config was read from.
#[test]
fn no_junit_names_the_judged_tree() {
    let (r, g, p, head) = {
        let (r, g, p, main) = repo("gate_entrega = \"true\"\n");
        (r, g, p, main)
    };
    let req = Request {
        project: p.clone(),
        gestion: g.path().to_path_buf(),
        head: head.clone(),
        ..Request::default()
    };
    let err = deliver(&req, &GitCli, r.path()).unwrap_err().to_string();
    assert!(err.contains(NO_JUNIT), "{err}");
    assert!(err.contains(&head), "the error names the tree: {err}");
    assert!(err.contains(".agent-relay/proyecto.toml"), "{err}");
}

/// GATE-CONFIG-HEAD regression (G-3529 `unknown field mapa`, G-3539
/// `unknown field consulta in mapa`): a head that adds a new top-level key
/// and a new nested `[mapa]` key in the same commit as the code that reads
/// them is judged tolerantly — delivery passes and reads the known junit.
#[test]
fn a_head_with_new_unknown_config_keys_still_delivers() {
    let (r, g, p, main) = repo("gate_entrega = \"true\"\n");
    git(&p, &["update-ref", "refs/remotes/origin/main", &main]);
    git(&p, &["checkout", "-q", "-b", "dev"]);
    std::fs::write(
        p.join(".agent-relay/proyecto.toml"),
        "gate_entrega = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\njunit = \"r/a.xml\"\nclave_nueva = 1\n[mapa]\nconsulta = \"y\"\n",
    )
    .unwrap();
    relay_gate::arbol_generado::escribir_vigente(&p).unwrap();
    git(&p, &["add", "."]);
    git(&p, &["commit", "-q", "-m", "pr"]);
    let tip = git(&p, &["rev-parse", "HEAD"]);
    git(&p, &["checkout", "-q", "main"]);
    let req = Request {
        project: p.clone(),
        gestion: g.path().to_path_buf(),
        head: tip,
        class: "mejora".to_string(),
        ..Request::default()
    };
    let report = deliver(&req, &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok, "{}", report.output);
    assert_eq!(book(g.path())[0]["resultado"], "ok-incremental");
}

/// The pure lock rule: changed keys are named, a seal covers them, and
/// equal gate config refuses nothing.
#[test]
fn the_lock_rule_names_keys_and_honours_the_seal() {
    let main =
        relay_config::proyecto::desde_texto("gate = \"true\"\n", Path::new("main.toml")).unwrap();
    let pr = relay_config::proyecto::desde_texto(
        "gate = \"make check\"\njunit = \"r/a.xml\"\n",
        Path::new("pr.toml"),
    )
    .unwrap();
    let claves = claves_gate_cambiadas(&main, &pr);
    assert_eq!(claves, ["gate", "junit"]);
    let rechazo = rechazo_candado(&claves, None).unwrap();
    assert!(rechazo.contains("gate"), "{rechazo}");
    assert!(rechazo.contains("junit"), "{rechazo}");
    assert_eq!(rechazo_candado(&claves, Some("owner OK M-2")), None);
    assert_eq!(rechazo_candado(&claves, Some("  ")), Some(rechazo.clone()));
    assert_eq!(
        claves_gate_cambiadas(&main, &main),
        Vec::<String>::new(),
        "unchanged gate config refuses nothing"
    );
    assert_eq!(rechazo_candado(&[], None), None);
}

/// CANDADO-CLAVES-GATE: what the gate selects, runs over the tree or excuses
/// needs the seal too, each key on its own; a comment in them does not.
#[test]
fn what_the_gate_proves_is_locked_key_by_key() {
    let leer = |texto: &str| {
        relay_config::proyecto::desde_texto(texto, Path::new("proyecto.toml")).unwrap()
    };
    let base = "tests_arbol = [\"arch::\"]\nfallos_conocidos = \"known.txt\"\n\
                [seleccion]\nunidades = \"crates\"\ngrafo = \"cargo\"\n\
                por_unidad = \"-p {unidad}\"\ntodas = \"--workspace\"\n";
    let main = leer(base);
    for (clave, de, a) in [
        ("seleccion", "\"crates\"", "\"packages\""),
        ("tests_arbol", "[\"arch::\"]", "[]"),
        ("fallos_conocidos", "known.txt", "other.txt"),
    ] {
        let claves = claves_gate_cambiadas(&main, &leer(&base.replace(de, a)));
        assert_eq!(claves, [clave]);
        let rechazo = rechazo_candado(&claves, None).unwrap();
        assert!(rechazo.contains(clave), "{rechazo}");
        assert_eq!(rechazo_candado(&claves, Some("owner OK M-2")), None);
    }
    let comentado = base.replace("[seleccion]\n", "# why\n[seleccion]\n# units\n");
    assert_eq!(
        claves_gate_cambiadas(&main, &leer(&comentado)),
        Vec::<String>::new()
    );
}

/// CANDADO-GATE-SOLO-PR: a PR behind main that never touched the gate
/// config is not charged main's own change to it (#1845 after #1856); a PR
/// that does change it still needs the seal.
#[test]
fn a_pr_behind_main_is_judged_by_its_own_gate_change() {
    let (_r, _g, p, base) = repo("gate = \"true\"\n");
    git(&p, &["checkout", "-q", "-b", "dev"]);
    std::fs::write(p.join("otro.txt"), "x").unwrap();
    git(&p, &["add", "."]);
    git(&p, &["commit", "-q", "-m", "pr sin config"]);
    let limpia = git(&p, &["rev-parse", "HEAD"]);
    git(&p, &["checkout", "-q", "-b", "cambia", &base]);
    std::fs::write(p.join(".agent-relay/proyecto.toml"), "gate = \"false\"\n").unwrap();
    git(&p, &["add", "."]);
    git(&p, &["commit", "-q", "-m", "pr con config"]);
    let sucia = git(&p, &["rev-parse", "HEAD"]);
    git(&p, &["checkout", "-q", "main"]);
    std::fs::write(p.join(".agent-relay/proyecto.toml"), "gate = \"make\"\n").unwrap();
    git(&p, &["add", "."]);
    git(&p, &["commit", "-q", "-m", "main cambia el gate"]);
    let main = git(&p, &["rev-parse", "HEAD"]);
    assert!(
        rechazo_candado_gate(&GitCli, &p, &main, &limpia, None)
            .unwrap()
            .is_some(),
        "head against main charges the PR main's change (the old reading)"
    );
    assert_eq!(
        rechazo_candado_pr(&GitCli, &p, &main, &limpia, None).unwrap(),
        None,
        "the PR changed no gate key"
    );
    assert!(
        rechazo_candado_pr(&GitCli, &p, &main, &sucia, None)
            .unwrap()
            .is_some(),
        "a PR that changes the gate still needs the seal"
    );
}
