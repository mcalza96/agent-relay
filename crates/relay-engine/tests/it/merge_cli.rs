//! Native `mergear` (`merge_cli`): resolves the request or line of a PR and
//! queues the merge over the registered head. Replaces the Python tests of
//! `approvals._mergear_encolado`/`_encolar_cli`: `test_merge_idempotente::DedupeTest`
//! (manual half), `test_merge_motivo_y_dedupe::DedupeTest` (manual half),
//! `test_merge_candados_reintento::test_01/test_02`,
//! `test_merge_lote_linea::MismaLineaEnAutoYEnCliTest` (CLI half) and the
//! CLI doubles of `test_fondo_a_eventos`, `test_frontera_cero_nucleo` and
//! `test_salida_corta`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FalsoGitHub;
use relay_engine::lanzamiento::ubicacion;
use relay_engine::merge_cli::{mergear, Mergear, MSJ_SIN_ROJO_CON_PEDIDO};
use relay_engine::merge_encolar::{encolar_merge, Encargo, Salida};
use relay_engine::merge_previo::Previo;
use relay_git::arbol::GitCli;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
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

struct Caso {
    _d: tempfile::TempDir,
    gestion: PathBuf,
    root: PathBuf,
    project: PathBuf,
    head: String,
}

fn caso() -> Caso {
    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    let project = base.join("app");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["config", "user.email", "t@t"]);
    git(&project, &["config", "user.name", "t"]);
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!("ui = false\ngestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    std::fs::write(project.join("a.txt"), "uno\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qm", "base"]);
    let main = git(&project, &["rev-parse", "HEAD"]);
    git(&project, &["update-ref", "refs/remotes/origin/main", &main]);
    std::fs::write(project.join("a.txt"), "dos\n").unwrap();
    git(&project, &["commit", "-qam", "pr"]);
    let head = git(&project, &["rev-parse", "HEAD"]);
    std::fs::write(
        gestion.join(".sesiones/aprobaciones.jsonl"),
        format!("{}\n", json!({"pr": 7, "sha": head, "por": "tecnica"})),
    )
    .unwrap();
    Caso {
        _d: d,
        gestion,
        root,
        project,
        head,
    }
}

fn lanzar(c: &Caso, ids: &[&str]) {
    let log: String = ids
        .iter()
        .map(|id| {
            let (dir, rama) = ubicacion(&c.project, id);
            format!(
                "{}\n",
                json!({"id": id, "ticket": "T", "pm": "PM-x", "project": c.project,
                       "directory": dir, "branch": rama, "base": "main"})
            )
        })
        .collect();
    std::fs::write(c.root.join(".lanzar/log"), log).unwrap();
}

fn recibo(c: &Caso, id: &str, extra: Value) {
    let mut d = json!({"id": id, "pr": 7, "status": "delivered", "pr_head": c.head,
                       "project": c.project, "commit": "c1", "pm": "PM-x", "preview": ""});
    for (k, v) in extra.as_object().unwrap() {
        d[k] = v.clone();
    }
    std::fs::write(c.root.join(format!(".lanzar/{id}.delivery")), d.to_string()).unwrap();
}

fn por_pr<'a>(c: &'a Caso, f: &'a FalsoGitHub) -> Mergear<'a> {
    Mergear {
        root: &c.root,
        pedido: None,
        pr: Some(7),
        candados_ok: None,
        sin_rojo: None,
        head: None,
        merge_auto: false,
        git: &GitCli,
        forja: f,
        relay: Path::new("/no/existe/bin/relay"),
    }
}

fn fila(c: &Caso, id: &str) -> Value {
    let filas = relay_gate::cola_io::leer(&c.gestion).unwrap();
    serde_json::to_value(filas.iter().find(|f| f.id == id).unwrap()).unwrap()
}

fn gate(v: &Value) -> String {
    assert_eq!(v["estado"], "merge-encolado", "{v}");
    v["gate_pedido"].as_str().unwrap().to_string()
}

#[test]
fn by_pr_the_single_request_is_queued_over_the_registered_head() {
    let c = caso();
    lanzar(&c, &["T-1"]);
    recibo(&c, "T-1", json!({}));
    let f = FalsoGitHub::default();
    let id = gate(&mergear(&por_pr(&c, &f)).unwrap());
    let fila = fila(&c, &id);
    assert_eq!(fila["tipo"], "merge");
    assert_eq!(fila["head"], json!(c.head));
    assert_eq!(fila["origen"], json!({"request_id": "T-1", "pr": 7}));
}

#[test]
fn the_cli_and_the_auto_merge_leave_one_live_row() {
    let c = caso();
    lanzar(&c, &["T-1"]);
    recibo(&c, "T-1", json!({}));
    let f = FalsoGitHub::default();
    let auto = encolar_merge(&Encargo {
        previo: Previo {
            project: &c.project,
            root: &c.root,
            gestion: &c.gestion,
            pr: 7,
            head: Some(&c.head),
            candados_ok: None,
            merge_auto: true,
            linea: None,
            git: &GitCli,
            forja: &f,
        },
        ticket: Some("T"),
        pm: Some("PM-x"),
        request_id: Some("T-1"),
        sin_rojo: None,
        relay: Path::new("/no/existe/bin/relay"),
    })
    .unwrap();
    let Salida::Encolado(auto) = auto else {
        panic!("{auto:?}")
    };
    let manual = gate(&mergear(&por_pr(&c, &f)).unwrap());
    assert_eq!(manual, auto);
    assert_eq!(relay_gate::cola_io::leer(&c.gestion).unwrap().len(), 1);
    let de_nuevo = gate(&mergear(&por_pr(&c, &f)).unwrap());
    assert_eq!(de_nuevo, auto);
}

#[test]
fn the_registered_lock_authorization_is_inherited_only_over_its_head() {
    let c = caso();
    lanzar(&c, &["T-1"]);
    let f = FalsoGitHub::default();
    recibo(
        &c,
        "T-1",
        json!({"candados_ok": "motivo M-1", "candados_ok_head": c.head}),
    );
    let id = gate(&mergear(&por_pr(&c, &f)).unwrap());
    assert_eq!(fila(&c, &id)["candados_ok"], "motivo M-1");

    let otro = caso();
    lanzar(&otro, &["T-1"]);
    recibo(
        &otro,
        "T-1",
        json!({"candados_ok": "motivo M-1", "candados_ok_head": "b".repeat(40)}),
    );
    let id = gate(&mergear(&por_pr(&otro, &f)).unwrap());
    assert!(fila(&otro, &id)["candados_ok"].is_null());

    let previo = caso();
    lanzar(&previo, &["T-1"]);
    recibo(&previo, "T-1", json!({"candados_ok": "motivo M-1"}));
    let id = gate(&mergear(&por_pr(&previo, &f)).unwrap());
    assert!(fila(&previo, &id)["candados_ok"].is_null());
}

#[test]
fn a_line_pr_goes_by_its_line_like_the_auto_merge() {
    let c = caso();
    lanzar(&c, &["T-1", "T-2"]);
    recibo(&c, "T-1", json!({"linea": "linea-x"}));
    recibo(&c, "T-2", json!({"linea": "linea-x"}));
    let f = FalsoGitHub::default();
    let id = gate(&mergear(&por_pr(&c, &f)).unwrap());
    assert_eq!(
        fila(&c, &id)["origen"],
        json!({"linea": "linea-x", "pr": 7})
    );
}

#[test]
fn refusals_are_errors_and_queue_nothing() {
    let c = caso();
    let f = FalsoGitHub::default();
    let sin_nada = Mergear {
        pr: None,
        ..por_pr(&c, &f)
    };
    assert_eq!(mergear(&sin_nada).unwrap_err(), "indica --pedido o --pr");
    assert!(mergear(&por_pr(&c, &f))
        .unwrap_err()
        .contains("sin pedido: no hay retoque propio"));
    lanzar(&c, &["T-1", "T-2"]);
    recibo(&c, "T-1", json!({}));
    recibo(&c, "T-2", json!({}));
    let e = mergear(&por_pr(&c, &f)).unwrap_err();
    assert_eq!(e, "PR #7: 2 entregas pendientes lo registran; usa --pedido");
    let con_pedido = Mergear {
        pedido: Some("T-1"),
        sin_rojo: Some("motivo"),
        ..por_pr(&c, &f)
    };
    assert_eq!(mergear(&con_pedido).unwrap_err(), MSJ_SIN_ROJO_CON_PEDIDO);
    std::fs::write(c.gestion.join(".sesiones/aprobaciones.jsonl"), "").unwrap();
    let sin_firma = Mergear {
        pedido: Some("T-1"),
        ..por_pr(&c, &f)
    };
    assert!(mergear(&sin_firma).is_err());
    assert!(relay_gate::cola_io::leer(&c.gestion).unwrap().is_empty());
}
