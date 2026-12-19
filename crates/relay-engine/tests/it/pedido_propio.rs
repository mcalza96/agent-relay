//! MERGE-PR-DEL-PO: `registrar-pr --pedido-propio` creates the request a PR
//! the PO opened by hand is missing, and refuses everything else.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_avisos::envio::Entorno;
use relay_core::testkit::github::FalsoGitHub;
use relay_core::testkit::repo::Repo;
use relay_engine::lanzamiento::entrada;
use relay_engine::pedido_propio::{crear, pedido_de, Propio};
use relay_engine::registro_pr::{registrar, Registro};
use relay_git::arbol::GitCli;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct Mundo;

impl Entorno for Mundo {
    fn destinos(&self, _: &str, _: Option<&str>, _: Option<u64>) -> Vec<String> {
        vec!["PO".to_string()]
    }
    fn asistente(&self) -> String {
        "asistente".to_string()
    }
    fn ventana_s(&self) -> f64 {
        60.0
    }
    fn epoch(&self) -> f64 {
        1000.0
    }
    fn cuando(&self) -> String {
        "2026-12-17T12:00:00-03:00".to_string()
    }
    fn despertar(&self, _: &str) {}
}

struct Caso {
    _repo: Repo,
    root: PathBuf,
    project: PathBuf,
    head: String,
}

/// An application with a bare `origin`, `main`, and the PO's branch `rama`.
fn caso(rama: &str) -> Caso {
    let mut repo = Repo::nuevo().unwrap();
    let gestion = repo.base().join("gestion");
    let root = gestion.join("inbox");
    let project = repo.app().to_path_buf();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    repo.escribir(
        ".agent-relay/proyecto.toml",
        &format!("gestion = '{}'\nui = false\n", gestion.display()),
    )
    .unwrap();
    repo.escribir("a.txt", "uno\n").unwrap();
    repo.cometer("base").unwrap();
    repo.git(&["push", "-q", "origin", "main"]).unwrap();
    repo.git(&["checkout", "-qb", rama]).unwrap();
    repo.escribir("a.txt", "dos\n").unwrap();
    let head = repo.cometer("cambio del po").unwrap();
    repo.git(&["checkout", "-q", "main"]).unwrap();
    Caso {
        _repo: repo,
        root,
        project,
        head,
    }
}

fn forja(rama: &str, head: &str, autor: &str, yo: &str, estado: &str) -> FalsoGitHub {
    let pr = json!({"number": 9, "state": estado, "draft": false, "title": "Arregla algo",
        "html_url": "https://github.com/o/app/pull/9", "user": {"login": autor},
        "base": {"ref": "main", "repo": {"full_name": "o/app"}},
        "head": {"ref": rama, "sha": head, "repo": {"full_name": "o/app"}}});
    FalsoGitHub::default()
        .con("repo visto", Ok("o/app"))
        .con("repo view", Ok("o/app"))
        .con("api repos/o/app/pulls/9", Ok(&pr.to_string()))
        .con("api user", Ok(&json!({"login": yo}).to_string()))
}

fn correr(c: &Caso, sha: &str, buzon: &str, gh: &FalsoGitHub) -> Result<String, String> {
    crear(&Propio {
        root: &c.root,
        project: &c.project,
        pr: 9,
        sha,
        buzon,
        git: &GitCli,
        forja: gh,
        cuando: "2026-12-17T12:00:00-03:00",
    })
}

#[test]
fn the_po_gets_a_request_for_its_own_pr_that_registrar_can_find() {
    let c = caso("po/algo");
    let gh = forja("po/algo", &c.head, "dueno", "dueno", "open");
    let id = correr(&c, &c.head, "PO", &gh).unwrap();
    assert_eq!(id, pedido_de(9));
    // The one launch record the rest of the flow reads.
    let e = entrada(&c.root, &id, &GitCli).unwrap();
    assert_eq!(e["branch"], json!("po/algo"));
    assert_eq!(e["ticket"], json!(id));
    // Delivered at the PR head, marked as the PO's own.
    let recibo = relay_log::receipt_at(&c.root, &id).unwrap();
    assert_eq!(recibo["status"], json!("delivered"), "{recibo}");
    assert_eq!(recibo["commit"], json!(c.head));
    assert_eq!(recibo["propio"], json!("PO"));
}

#[test]
fn asking_twice_answers_the_same_request_and_writes_nothing_new() {
    let c = caso("po/algo");
    let gh = forja("po/algo", &c.head, "dueno", "dueno", "open");
    let primero = correr(&c, &c.head, "PO", &gh).unwrap();
    let antes = relay_log::launches_at(&c.root).len();
    let segundo = correr(&c, &c.head, "PO", &gh).unwrap();
    assert_eq!(primero, segundo);
    assert_eq!(relay_log::launches_at(&c.root).len(), antes);
}

#[test]
fn a_caller_that_is_not_the_po_is_refused() {
    let c = caso("po/algo");
    let gh = forja("po/algo", &c.head, "dueno", "dueno", "open");
    let e = correr(&c, &c.head, "PM-nucleo", &gh).unwrap_err();
    assert!(e.contains("es del rol po"), "{e}");
    assert!(relay_log::launches_at(&c.root).is_empty());
}

#[test]
fn a_pr_by_someone_else_is_refused() {
    let c = caso("po/algo");
    let gh = forja("po/algo", &c.head, "otra-persona", "dueno", "open");
    let e = correr(&c, &c.head, "PO", &gh).unwrap_err();
    assert!(e.contains("solo acepta un PR del propio autor"), "{e}");
    assert!(relay_log::launches_at(&c.root).is_empty());
}

#[test]
fn a_dev_pr_already_has_its_request() {
    let c = caso("dev/T-1");
    let gh = forja("dev/T-1", &c.head, "dueno", "dueno", "open");
    let e = correr(&c, &c.head, "PO", &gh).unwrap_err();
    assert!(e.contains("registrar-pr --pedido"), "{e}");
}

#[test]
fn a_head_that_is_not_the_reviewed_sha_is_refused() {
    let c = caso("po/algo");
    let gh = forja("po/algo", &c.head, "dueno", "dueno", "open");
    let otro = "0".repeat(40);
    let e = correr(&c, &otro, "PO", &gh).unwrap_err();
    assert!(e.contains("no corresponde al head real"), "{e}");
}

#[test]
fn a_closed_pr_is_refused() {
    let c = caso("po/algo");
    let gh = forja("po/algo", &c.head, "dueno", "dueno", "closed");
    let e = correr(&c, &c.head, "PO", &gh).unwrap_err();
    assert!(e.contains("no está abierto"), "{e}");
}

/// The request the PO's PR gets is one `registrar-pr` accepts like any other:
/// it observes the PR, takes the head and leaves it registered.
#[test]
fn registrar_pr_registers_the_own_request_like_any_other() {
    let c = caso("po/algo");
    let mut gh = forja_con_lista(&c.head);
    let id = correr(&c, &c.head, "PO", &gh).unwrap();
    let fila = registrar_pr(&c, &id, &c.head, &mut gh).unwrap();
    assert_eq!(fila["pr"], json!(9), "{fila}");
    let recibo = relay_log::receipt_at(&c.root, &id).unwrap();
    assert_eq!(recibo["pr"], json!(9), "{recibo}");
    assert_eq!(recibo["pr_head"], json!(c.head), "{recibo}");
    // The two things `aprobar` and `mergear` read before queueing: the PR has
    // a request, and its registered head is the one that was reviewed.
    assert_eq!(relay_request::recibos::pedidos_de_pr(&c.root, 9), vec![id]);
    assert_eq!(
        relay_request::recibos::head_registrado(&c.root, 9).unwrap(),
        Some(c.head.clone())
    );
}

fn revisar_como(c: &Caso, id: &str, por: &str) -> Result<Value, String> {
    use relay_engine::revisar_aplicar::{revisar, Revision};
    revisar(&Revision {
        root: &c.root,
        id,
        veredicto: "ok",
        motivo: "",
        causa: "",
        por,
        git: &GitCli,
        forja: &FalsoGitHub::default(),
        relay: Path::new("/no/existe/bin/relay"),
    })
    .map(|h| h.fila)
}

/// No self-review: the PO that created the request cannot approve it; a PM can.
#[test]
fn the_po_cannot_review_ok_its_own_request_but_a_pm_can() {
    let c = caso("po/algo");
    let gh = forja("po/algo", &c.head, "dueno", "dueno", "open");
    let id = correr(&c, &c.head, "PO", &gh).unwrap();
    let e = revisar_como(&c, &id, "PO").unwrap_err();
    assert!(e.contains("no se aprueba a sí mismo"), "{e}");
    let fila = revisar_como(&c, &id, "PM-nucleo").unwrap();
    assert_eq!(fila["veredicto"], "ok", "{fila}");
}

/// The launcher serves its queue from the table: a pending `.json` row would
/// let the motor launch a dev for a request that already has no use for one.
#[test]
fn the_own_request_never_stays_in_the_launcher_queue() {
    use relay_engine::lanzador::elegir::cola_pendiente;
    let c = caso("po/algo");
    let gh = forja("po/algo", &c.head, "dueno", "dueno", "open");
    let id = correr(&c, &c.head, "PO", &gh).unwrap();
    let en_cola: Vec<String> = cola_pendiente(&c.root)
        .iter()
        .filter_map(|e| e.datos["id"].as_str().map(str::to_string))
        .collect();
    assert!(!en_cola.contains(&id), "{id} sigue en la cola: {en_cola:?}");
}

/// The project must be the application that owns this inbox: a checkout that
/// belongs to another inbox (the tool's, for one) is refused before any PR is read.
#[test]
fn a_project_that_does_not_own_the_inbox_is_refused() {
    let c = caso("po/algo");
    let otro = caso("po/otra");
    let gh = forja("po/algo", &c.head, "dueno", "dueno", "open");
    let e = crear(&Propio {
        root: &c.root,
        project: &otro.project,
        pr: 9,
        sha: &c.head,
        buzon: "PO",
        git: &GitCli,
        forja: &gh,
        cuando: "2026-12-17T12:00:00-03:00",
    })
    .unwrap_err();
    assert!(e.contains("el buzón no corresponde al proyecto"), "{e}");
    assert!(relay_log::launches_at(&c.root).is_empty());
}

/// The command stamps the request with the machine's clock (`ahora_iso`), not
/// with a fixed test string: the event log must accept exactly that format.
#[test]
fn the_real_clock_stamp_is_accepted_by_the_event_log() {
    let c = caso("po/algo");
    let gh = forja("po/algo", &c.head, "dueno", "dueno", "open");
    let ahora = relay_core::tiempo::ahora_iso();
    let id = crear(&Propio {
        root: &c.root,
        project: &c.project,
        pr: 9,
        sha: &c.head,
        buzon: "PO",
        git: &GitCli,
        forja: &gh,
        cuando: &ahora,
    })
    .unwrap_or_else(|e| panic!("stamp {ahora:?} refused: {e}"));
    assert_eq!(id, "PO-9");
    let recibo = relay_log::receipt_at(&c.root, &id).unwrap();
    assert_eq!(recibo["status"], json!("delivered"), "{recibo}");
}

fn forja_con_lista(head: &str) -> FalsoGitHub {
    let pr = json!({"number": 9, "state": "open", "draft": false, "title": "Arregla algo",
        "html_url": "https://github.com/o/app/pull/9", "user": {"login": "dueno"},
        "base": {"ref": "main", "repo": {"full_name": "o/app"}},
        "head": {"ref": "po/algo", "sha": head, "repo": {"full_name": "o/app"}}});
    forja("po/algo", head, "dueno", "dueno", "open").con(
        "api repos/o/app/pulls?state=open&base=main&per_page=100",
        Ok(&json!([[pr]]).to_string()),
    )
}

fn registrar_pr(c: &Caso, id: &str, head: &str, gh: &mut FalsoGitHub) -> Result<Value, String> {
    let mut r = Registro {
        root: &c.root,
        request_id: id,
        pr: 9,
        sha: head,
        sin_rojo: None,
        candados_ok: None,
        estado_ok: None,
        firma: None,
        tool: Path::new("/no/existe"),
        cupo: Value::Null,
        git: &GitCli,
        forja: gh,
        relay: Path::new("/no/existe/bin/relay"),
        entorno: &Mundo,
    };
    registrar(&mut r)
}

/// A new head on the PO's branch, the way the PO fixes a returned PR.
fn nuevo_head(c: &mut Caso) -> String {
    c._repo.git(&["checkout", "-q", "po/algo"]).unwrap();
    c._repo.escribir("a.txt", "tres\n").unwrap();
    let head = c._repo.cometer("arreglo tras la devolución").unwrap();
    c._repo.git(&["checkout", "-q", "main"]).unwrap();
    head
}

/// A PM returns the PO's own PR (its receipt goes `superseded`); after the
/// fix, `--pedido-propio` mints the next attempt of the same line, which
/// `registrar-pr` takes and `aprobar`/`mergear` find. The returned one is
/// never read again.
#[test]
fn a_returned_own_pr_gets_a_new_attempt_for_the_new_head() {
    use relay_engine::revisar_aplicar::{revisar, Revision};
    let mut c = caso("po/algo");
    let mut gh = forja_con_lista(&c.head);
    let primero = correr(&c, &c.head, "PO", &gh).unwrap();
    registrar_pr(&c, &primero, &c.head.clone(), &mut gh).unwrap();
    revisar(&Revision {
        root: &c.root,
        id: &primero,
        veredicto: "devuelve",
        motivo: "falta un caso",
        causa: "rojo-dev",
        por: "PM-nucleo",
        git: &GitCli,
        forja: &FalsoGitHub::default(),
        relay: Path::new("/no/existe/bin/relay"),
    })
    .unwrap();
    let viejo = relay_log::receipt_at(&c.root, &primero).unwrap();
    assert_eq!(viejo["status"], json!("superseded"), "{viejo}");

    let head = nuevo_head(&mut c);
    let mut gh = forja_con_lista(&head);
    let segundo = correr(&c, &head, "PO", &gh).unwrap();
    assert_ne!(segundo, primero);
    // Same line as the returned attempt: the ticket is the lineage.
    let e = entrada(&c.root, &segundo, &GitCli).unwrap();
    assert_eq!(e["ticket"], json!(pedido_de(9)), "{e}");
    assert_eq!(e["retry"], json!(true), "{e}");
    let recibo = relay_log::receipt_at(&c.root, &segundo).unwrap();
    assert_eq!(recibo["status"], json!("delivered"), "{recibo}");
    assert_eq!(recibo["commit"], json!(head));

    let fila = registrar_pr(&c, &segundo, &head, &mut gh).unwrap();
    assert_eq!(fila["pr"], json!(9), "{fila}");
    // What `aprobar` and `mergear` read: only the new attempt, at the new head.
    assert_eq!(
        relay_request::recibos::pedidos_de_pr(&c.root, 9),
        vec![segundo.clone()]
    );
    assert_eq!(
        relay_request::recibos::head_registrado(&c.root, 9).unwrap(),
        Some(head.clone())
    );

    // Asking again for the same head answers the live attempt, writes nothing.
    let antes = relay_log::launches_at(&c.root).len();
    let tercero = correr(&c, &head, "PO", &gh).unwrap();
    assert_eq!(tercero, segundo);
    assert_eq!(relay_log::launches_at(&c.root).len(), antes);
}
