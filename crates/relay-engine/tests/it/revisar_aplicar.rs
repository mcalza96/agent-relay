//! MOTOR-REVISAR native: `revisar` writes the verdict on the receipt and,
//! with `ok`, retries the auto-merge over the PR's registered head.
//! Replaces `test_motor_revisar` (devuelve/ok/cli),
//! `test_merge_sin_segunda_revision::test_revisar_ok_sigue_disparando_merge_si_cumple`,
//! `test_merge_head_de_la_pr::test_revisar_ok_encola_el_pr_head_no_el_commit_del_dev`
//! and `test_merge_candados_reintento::test_04_revisar_ok_pasa_el_head_de_la_pr_no_el_del_dev`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FalsoGitHub;
use relay_engine::revisar_aplicar::{revisar, Hecho, Revision};
use relay_git::arbol::GitCli;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PR_HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const PM: &str = "PM-x";

struct Caso {
    _d: tempfile::TempDir,
    root: PathBuf,
    gestion: PathBuf,
}

fn caso(recibo: Option<Value>) -> Caso {
    let d = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(d.path()).unwrap();
    let project = base.join("app");
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join("epic-x")).unwrap();
    std::fs::write(gestion.join("epic-x/STATUS.md"), "| T-1 | reported |\n").unwrap();
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!("gestion = \"{}\"\n", gestion.display()),
    )
    .unwrap();
    std::fs::write(
        root.join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"claude\"\n[roles.tecnica]\nbuzon = \"claude\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join(".lanzar/log"),
        format!(
            "{}\n",
            json!({"id": "T-1", "ticket": "T", "pm": PM, "project": project})
        ),
    )
    .unwrap();
    if let Some(r) = recibo {
        std::fs::write(root.join(".lanzar/T-1.delivery"), r.to_string()).unwrap();
    }
    Caso {
        _d: d,
        root,
        gestion,
    }
}

fn como(c: &Caso, por: &str, veredicto: &str, motivo: &str, causa: &str) -> Result<Hecho, String> {
    revisar(&Revision {
        root: &c.root,
        id: "T-1",
        veredicto,
        motivo,
        causa,
        por,
        git: &GitCli,
        forja: &FalsoGitHub::default(),
        relay: Path::new("/no/existe/bin/relay"),
    })
}

fn recibo(c: &Caso) -> Value {
    // FUENTE-UNICA-R4: row first (batch gap-fill inside relay-log), then file.
    let base = relay_log::connect_if_present(&relay_log::ruta_db(&c.root));
    if let Ok(pid) = relay_core::ids::PedidoId::nuevo("T-1") {
        if let Ok(docs) = relay_log::mostrar_recibos(base.as_ref(), &c.root, &[pid]) {
            if let Some(Some(v)) = docs.get("T-1") {
                return v.clone();
            }
        }
    }
    serde_json::from_str(&std::fs::read_to_string(c.root.join(".lanzar/T-1.delivery")).unwrap())
        .unwrap()
}

/// Was `test_motor_revisar::test_devuelve_no_escribe_tablero`.
#[test]
fn devuelve_writes_the_verdict_prints_the_recipe_and_leaves_the_board() {
    let c = caso(Some(
        json!({"id": "T-1", "commit": COMMIT, "status": "delivered"}),
    ));
    let antes = std::fs::read(c.gestion.join("epic-x/STATUS.md")).unwrap();
    let hecho = como(&c, PM, "devuelve", "faltó evidencia", "revision-calidad").unwrap();
    let r = &recibo(&c)["revision"];
    assert_eq!(
        (
            &r["veredicto"],
            &r["commit"],
            &r["por"],
            &r["motivo"],
            &r["causa"]
        ),
        (
            &json!("devuelve"),
            &json!(COMMIT),
            &json!(PM),
            &json!("faltó evidencia"),
            &json!("revision-calidad")
        )
    );
    assert!(r["fecha"].as_str().unwrap().ends_with("+00:00"), "{r}");
    // The closed cause rides on the receipt top level, so the typed
    // `Devuelto` event a later supersede derives carries it.
    assert_eq!(recibo(&c)["causa"], json!("revision-calidad"));
    assert_eq!(hecho.fila["causa"], json!("revision-calidad"));
    assert_eq!(
        hecho.marcar.as_deref(),
        Some(
            format!(
                "relay status marcar {} T returned --nota \"faltó evidencia\"",
                c.gestion.display()
            )
            .as_str()
        )
    );
    assert_eq!(
        std::fs::read(c.gestion.join("epic-x/STATUS.md")).unwrap(),
        antes
    );
}

/// A `devuelve` without a closed cause is refused, even with motive.
#[test]
fn devuelve_without_a_closed_cause_is_refused() {
    let c = caso(Some(
        json!({"id": "T-1", "commit": COMMIT, "status": "delivered"}),
    ));
    let e = como(&c, PM, "devuelve", "faltó evidencia", "").unwrap_err();
    assert!(e.contains("--causa"), "{e}");
    let e = como(&c, PM, "devuelve", "faltó evidencia", "no-existe").unwrap_err();
    assert!(e.contains("--causa"), "{e}");
    assert!(recibo(&c).get("revision").is_none());
}

/// Was `test_revisar_ok_dispara_el_merge...` and the PR-head pins: `ok`
/// retries the merge without passing the dev's commit, so the registered
/// head (another sha) is judged instead of the merge being dropped.
#[test]
fn ok_retries_the_merge_over_the_registered_head_not_the_dev_commit() {
    let c = caso(Some(json!({"id": "T-1", "commit": COMMIT, "pr": 7,
                              "pr_head": PR_HEAD, "status": "delivered"})));
    let hecho = como(&c, PM, "ok", "", "").unwrap();
    assert!(hecho.marcar.is_none());
    assert_eq!(hecho.fila["veredicto"], "ok");
    assert_eq!(hecho.fila["pr"], 7);
    assert_eq!(
        hecho.fila["merge_auto"], "merge-pendiente",
        "{}",
        hecho.fila
    );
    assert_eq!(recibo(&c)["revision"]["commit"], COMMIT);
}

/// Without a PR there is nothing to merge: the verdict alone is written.
#[test]
fn ok_without_a_pr_only_writes_the_verdict() {
    let c = caso(Some(
        json!({"id": "T-1", "commit": COMMIT, "status": "delivered"}),
    ));
    let hecho = como(&c, PM, "ok", "", "").unwrap();
    assert!(hecho.fila.get("merge_auto").is_none(), "{}", hecho.fila);
    assert_eq!(recibo(&c)["revision"]["veredicto"], "ok");
}

/// The dev and a foreign PM cannot judge; no receipt, no review.
#[test]
fn only_the_owner_pm_or_the_po_reviews_a_delivered_receipt() {
    let c = caso(Some(
        json!({"id": "T-1", "commit": COMMIT, "status": "delivered"}),
    ));
    assert!(como(&c, "dev-T", "ok", "", "").is_err());
    assert!(como(&c, "PM-otro", "ok", "", "").is_err());
    assert!(como(&c, "claude", "ok", "", "").is_ok());
    assert!(recibo(&c).get("revision").is_some());
    let sin = caso(None);
    let e = como(&sin, PM, "ok", "", "").unwrap_err();
    assert!(e.contains("sin entrega registrada"), "{e}");
    let e = como(&c, PM, "devuelve", "", "").unwrap_err();
    assert!(!e.is_empty());
}

fn git(repo: &Path, args: &[&str]) -> String {
    let o = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// MERGE-MOTIVO-PERDIDO: `ok` over a PR whose precheck rejects reports the
/// literal motive in `merge_auto` instead of a bare `merge-rechazado`.
#[test]
fn ok_with_a_rejecting_precheck_reports_the_motive() {
    let d = tempfile::TempDir::new().unwrap();
    let base = std::fs::canonicalize(d.path()).unwrap();
    let project = base.join("app");
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    std::fs::create_dir_all(gestion.join("epic-x")).unwrap();
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["config", "user.email", "t@t"]);
    git(&project, &["config", "user.name", "t"]);
    std::fs::write(project.join("a.txt"), "uno\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qm", "base"]);
    let main = git(&project, &["rev-parse", "HEAD"]);
    git(&project, &["update-ref", "refs/remotes/origin/main", &main]);
    // Production delta plus a test named with an incident id: rule 1 stays
    // out (the diff touches a module), rule 2 fires.
    std::fs::write(project.join("a.txt"), "dos\n").unwrap();
    std::fs::create_dir_all(project.join("tests")).unwrap();
    // Same as merge_auto: incident id built at runtime, never a literal.
    let id = format!("m{}", 1447);
    std::fs::write(
        project.join(format!("tests/test_{id}.py")),
        format!("def test_{id}_rechazo():\n    assert True\n"),
    )
    .unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qam", "pr"]);
    let head = git(&project, &["rev-parse", "HEAD"]);
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!("gestion = \"{}\"\nui = false\n", gestion.display()),
    )
    .unwrap();
    std::fs::write(
        root.join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"claude\"\n[roles.tecnica]\nbuzon = \"claude\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join(".lanzar/log"),
        format!(
            "{}\n",
            json!({"id": "T-1", "ticket": "T", "pm": PM, "project": project})
        ),
    )
    .unwrap();
    std::fs::write(
        root.join(".lanzar/T-1.delivery"),
        json!({"id": "T-1", "commit": COMMIT, "pr": 7, "pr_head": head,
               "status": "delivered", "project": project})
        .to_string(),
    )
    .unwrap();
    std::fs::write(gestion.join("epic-x/STATUS.md"), "| T-1 | reported |\n").unwrap();
    std::fs::write(
        gestion.join(".sesiones/aprobaciones.jsonl"),
        format!("{}\n", json!({"pr": 7, "sha": head, "por": "tecnica"})),
    )
    .unwrap();
    let c = Caso {
        _d: d,
        root,
        gestion,
    };
    let hecho = como(&c, PM, "ok", "", "").unwrap();
    assert_eq!(
        hecho.fila["merge_auto"]["estado"], "merge-rechazado",
        "{}",
        hecho.fila
    );
    assert!(
        hecho.fila["merge_auto"]["motivo"]
            .as_str()
            .is_some_and(|m| m.contains("test-types rule 2 (D-334)")),
        "{}",
        hecho.fila
    );
}
