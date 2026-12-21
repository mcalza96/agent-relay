//! Native `mergear` (`merge_cli`): resolves the request or line of a PR and
//! queues the merge over the registered head. Replaces the Python tests of
//! `approvals._mergear_encolado`/`_encolar_cli`: `test_merge_idempotente::DedupeTest`
//! (manual half), `test_merge_motivo_y_dedupe::DedupeTest` (manual half),
//! `test_merge_candados_reintento::test_01/test_02`,
//! `test_merge_lote_linea::MismaLineaEnAutoYEnCliTest` (CLI half) and the
//! CLI doubles of `test_fondo_a_eventos`, `test_frontera_cero_nucleo` and
//! `test_salida_corta`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FakeGitHub;
use relay_core::testkit::repo::Repo;
use relay_engine::merge_previo::Previo;
use relay_engine_base::lanzamiento::ubicacion;
use relay_engine_entrega::merge_auto::{merge_si_cumple, Auto, Resultado, Veredicto};
use relay_engine_entrega::merge_cli::{mergear, Mergear, MSJ_SIN_ROJO_CON_PEDIDO};
use relay_engine_entrega::merge_encolar::{encolar_merge, Encargo, Salida};
use relay_git::arbol::GitCli;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct Caso {
    _repo: Repo,
    gestion: PathBuf,
    root: PathBuf,
    project: PathBuf,
    head: String,
}

fn caso() -> Caso {
    let mut repo = Repo::new().unwrap();
    let gestion = repo.base().join("gestion");
    let root = gestion.join("inbox");
    let project = repo.app().to_path_buf();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    repo.write(
        ".agent-relay/proyecto.toml",
        &format!("ui = false\ngestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    repo.write("a.txt", "uno\n").unwrap();
    let main = repo.commit("base").unwrap();
    repo.git(&["update-ref", "refs/remotes/origin/main", &main])
        .unwrap();
    repo.write("a.txt", "dos\n").unwrap();
    let head = repo.commit("pr").unwrap();
    Caso {
        _repo: repo,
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
                       "project": c.project, "commit": "c1", "pm": "PM-x", "preview": "",
                       "revision": {"veredicto": "ok", "commit": c.head, "por": "PM-x"}});
    for (k, v) in extra.as_object().unwrap() {
        d[k] = v.clone();
    }
    crate::recibo_tipado::escribir(&c.root, &d);
}

/// The supervisor's approval over the registered head, in the one source.
fn firmar(c: &Caso) {
    crate::recibo_tipado::aprobar(
        &c.root,
        7,
        &c.head,
        relay_core::evento::ApprovalSource::Supervisor,
        "tecnica",
        None,
    );
}

fn por_pr<'a>(c: &'a Caso, f: &'a FakeGitHub) -> Mergear<'a> {
    Mergear {
        root: &c.root,
        pedido: None,
        pr: Some(7),
        candados_ok: None,
        sin_rojo: None,
        head: None,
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
    firmar(&c);
    let f = FakeGitHub::default();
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
    firmar(&c);
    let f = FakeGitHub::default();
    let auto = encolar_merge(&Encargo {
        previo: Previo {
            project: &c.project,
            root: &c.root,
            gestion: &c.gestion,
            pr: 7,
            head: Some(&c.head),
            candados_ok: None,
            merge_auto: true,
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

/// ORIGEN-EN-LA-ESCRITURA: `mergear` over an order `merge_auto` already
/// queued on the same head returns the existing queue row (exit 0 path)
/// and records no second `EncoladaMerge`.
#[test]
fn mergear_over_an_auto_queued_head_returns_the_existing_row_without_a_second_encolada() {
    let c = caso();
    lanzar(&c, &["T-1"]);
    recibo(&c, "T-1", json!({}));
    firmar(&c);
    let f = FakeGitHub::default();
    let auto = merge_si_cumple(&Auto {
        root: &c.root,
        pr: 7,
        git: &GitCli,
        forja: &f,
        relay: Path::new("/no/existe/bin/relay"),
    })
    .unwrap();
    let Veredicto::Procede(Resultado::Encolado(auto_id)) = auto else {
        panic!("{auto:?}")
    };
    let encoladas = || -> i64 {
        let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
        base.query_row(
            "SELECT COUNT(*) FROM eventos WHERE tipo = 'EncoladaMerge'",
            [],
            |fila| fila.get(0),
        )
        .unwrap()
    };
    assert_eq!(encoladas(), 1, "merge_auto dejó una sola EncoladaMerge");
    let manual = mergear(&por_pr(&c, &f)).unwrap();
    assert_eq!(gate(&manual), auto_id, "devuelve la fila existente");
    assert_eq!(
        encoladas(),
        1,
        "mergear no registra un segundo EncoladaMerge"
    );
    assert_eq!(relay_gate::cola_io::leer(&c.gestion).unwrap().len(), 1);
}

#[test]
fn the_registered_lock_authorization_is_inherited_only_over_its_head() {
    let c = caso();
    lanzar(&c, &["T-1"]);
    let f = FakeGitHub::default();
    recibo(
        &c,
        "T-1",
        json!({"candados_ok": "motivo M-1", "candados_ok_head": c.head}),
    );
    firmar(&c);
    let id = gate(&mergear(&por_pr(&c, &f)).unwrap());
    assert_eq!(fila(&c, &id)["candados_ok"], "motivo M-1");

    let otro = caso();
    lanzar(&otro, &["T-1"]);
    recibo(
        &otro,
        "T-1",
        json!({"candados_ok": "motivo M-1", "candados_ok_head": "b".repeat(40)}),
    );
    firmar(&otro);
    let id = gate(&mergear(&por_pr(&otro, &f)).unwrap());
    assert!(fila(&otro, &id)["candados_ok"].is_null());

    let previo = caso();
    lanzar(&previo, &["T-1"]);
    recibo(&previo, "T-1", json!({"candados_ok": "motivo M-1"}));
    firmar(&previo);
    let id = gate(&mergear(&por_pr(&previo, &f)).unwrap());
    assert!(fila(&previo, &id)["candados_ok"].is_null());
}

#[test]
fn refusals_are_errors_and_queue_nothing() {
    let c = caso();
    let f = FakeGitHub::default();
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
    let sin_firma = Mergear {
        pedido: Some("T-1"),
        ..por_pr(&c, &f)
    };
    assert!(mergear(&sin_firma).is_err());
    assert!(relay_gate::cola_io::leer(&c.gestion).unwrap().is_empty());
}

/// PRECHEQUEO-UNICO (d): the manual `mergear` and the drainer take the same
/// decision when the signature is missing: one pending motive, no alarm, no
/// queue row.
#[test]
fn the_manual_merge_and_the_drainer_decide_the_same_without_a_signature() {
    let c = caso();
    lanzar(&c, &["T-1"]);
    recibo(&c, "T-1", json!({}));
    let f = FakeGitHub::default();
    let manual = mergear(&por_pr(&c, &f)).unwrap_err();
    let auto = merge_si_cumple(&Auto {
        root: &c.root,
        pr: 7,
        git: &GitCli,
        forja: &f,
        relay: Path::new("/no/existe/bin/relay"),
    })
    .unwrap();
    let motivo = match auto {
        Veredicto::Procede(Resultado::Pendiente(m)) => m,
        otro => panic!("{otro:?}"),
    };
    assert_eq!(manual, motivo, "misma decisión en los dos caminos");
    assert!(relay_gate::cola_io::leer(&c.gestion).unwrap().is_empty());
}

fn aprobadas(c: &Caso) -> i64 {
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    base.query_row(
        "SELECT COUNT(*) FROM eventos WHERE tipo IN ('Approved', 'Firmada')",
        [],
        |f| f.get(0),
    )
    .unwrap()
}

/// EVENTO-APROBADA (a): a PR whose review lives only on the receipt (no
/// `Approved` event) is not queued; the queue never fabricates the
/// approval. (e): queueing an approved head writes no approval either.
#[test]
fn the_queue_takes_only_a_recorded_approval_and_never_writes_one() {
    let c = caso();
    lanzar(&c, &["T-1"]);
    let doc = json!({"id": "T-1", "pr": 7, "status": "delivered", "pr_head": c.head,
                     "project": c.project, "commit": "c1", "pm": "PM-x", "preview": "",
                     "revision": {"veredicto": "ok", "commit": c.head, "por": "PM-x"}});
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), doc.to_string()).unwrap();
    let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    relay_log::importar_recibo(
        &mut base,
        &c.root,
        &relay_core::ids::PedidoId::nuevo("T-1").unwrap(),
        &doc,
        "2026-12-19T00:00:00Z",
        "test",
        "test/sin-aprobar#1",
    )
    .unwrap();
    drop(base);
    let f = FakeGitHub::default();
    let error = mergear(&por_pr(&c, &f)).unwrap_err();
    assert!(
        error.contains("faltan aprobaciones") && error.contains("dev_worktree aprobar"),
        "{error}"
    );
    assert_eq!(aprobadas(&c), 0, "a refusal records no approval");
    assert!(relay_gate::cola_io::leer(&c.gestion).unwrap().is_empty());

    crate::recibo_tipado::aprobar_revision(&c.root, &doc);
    assert_eq!(aprobadas(&c), 1);
    firmar(&c);
    assert_eq!(aprobadas(&c), 2);
    gate(&mergear(&por_pr(&c, &f)).unwrap());
    assert_eq!(aprobadas(&c), 2, "queueing records no approval");
}

/// The PR re-registered on `nuevo`, its review still on `viejo`.
fn re_registrar(c: &Caso, viejo: &str, nuevo: &str) -> Value {
    let doc = json!({"id": "T-1", "pr": 7, "status": "delivered", "pr_head": nuevo,
                     "project": c.project, "commit": "c1", "pm": "PM-x", "preview": "",
                     "revision": {"veredicto": "ok", "commit": viejo, "por": "PM-x"}});
    crate::recibo_tipado::escribir(&c.root, &doc);
    doc
}

fn notas_aprobadas(c: &Caso) -> Vec<Option<String>> {
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let mut q = base
        .prepare("SELECT json_extract(datos, '$.Approved.nota') FROM eventos WHERE tipo = 'Approved' ORDER BY id")
        .unwrap();
    q.query_map([], |f| f.get::<_, Option<String>>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// EVENTO-APROBADA + COLA-REUBICA-ARBOL: a new head whose merged tree is the
/// one approved on the old head enters the queue with that approval, recorded
/// as inherited (citing the old head); a new head with another tree does not.
#[test]
fn a_new_head_with_the_same_merge_inherits_the_approval_and_another_tree_is_refused() {
    let c = caso();
    lanzar(&c, &["T-1"]);
    let viejo = c.head.clone();
    recibo(&c, "T-1", json!({}));
    firmar(&c);
    assert_eq!(aprobadas(&c), 2, "the old head is approved");
    c._repo
        .git(&["commit", "-q", "--amend", "-m", "pr, reworded"])
        .unwrap();
    let nuevo = c._repo.git(&["rev-parse", "HEAD"]).unwrap();
    assert_ne!(nuevo, viejo);
    re_registrar(&c, &viejo, &nuevo);
    let f = FakeGitHub::default();
    let id = gate(&mergear(&por_pr(&c, &f)).unwrap());
    assert_eq!(fila(&c, &id)["head"], json!(nuevo));
    let notas = notas_aprobadas(&c);
    assert_eq!(notas.len(), 3, "{notas:?}");
    assert_eq!(
        notas[2].as_deref(),
        Some(format!("heredada de {}: misma fusión", &viejo[..12]).as_str())
    );

    let otro = caso();
    lanzar(&otro, &["T-1"]);
    let viejo = otro.head.clone();
    recibo(&otro, "T-1", json!({}));
    std::fs::write(otro.project.join("a.txt"), "tres\n").unwrap();
    otro._repo
        .git(&["commit", "-q", "-am", "otro árbol"])
        .unwrap();
    let distinto = otro._repo.git(&["rev-parse", "HEAD"]).unwrap();
    re_registrar(&otro, &viejo, &distinto);
    let error = mergear(&por_pr(&otro, &f)).unwrap_err();
    assert!(
        error.contains("faltan aprobaciones"),
        "refused on the new head: {error}"
    );
    assert_eq!(aprobadas(&otro), 1, "no approval is inherited across trees");
    assert!(relay_gate::cola_io::leer(&otro.gestion).unwrap().is_empty());
}
