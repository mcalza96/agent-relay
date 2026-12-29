//! MERGE-PR-DEL-PO: `registrar-pr --pedido-propio` creates the request a PR
//! the PO opened by hand is missing, and refuses everything else.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_avisos::testkit::EntornoFalso;
use relay_core::testkit::github::FakeGitHub;
use relay_core::testkit::repo::Repo;
use relay_engine::pedido_propio::{crear, pedido_de, Propio};
use relay_engine_base::lanzamiento::entrada;
use relay_engine_motor::registro_pr::{registrar, Registro};
use relay_git::arbol::GitCli;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct Caso {
    _repo: Repo,
    root: PathBuf,
    project: PathBuf,
    head: String,
}

/// An application with a bare `origin`, `main`, and the PO's branch `rama`.
fn caso(rama: &str) -> Caso {
    let mut repo = Repo::new().unwrap();
    let gestion = repo.base().join("gestion");
    let root = gestion.join("inbox");
    let project = repo.app().to_path_buf();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::write(
        root.join(".agent-relay/proyecto.toml"),
        "[roles.pm]\nbuzon = \"PM-nucleo\"\n",
    )
    .unwrap();
    repo.write(
        ".agent-relay/proyecto.toml",
        &format!("gestion = '{}'\nui = false\n", gestion.display()),
    )
    .unwrap();
    repo.write("a.txt", "uno\n").unwrap();
    repo.commit("base").unwrap();
    repo.git(&["push", "-q", "origin", "main"]).unwrap();
    repo.git(&["checkout", "-qb", rama]).unwrap();
    repo.write("a.txt", "dos\n").unwrap();
    let head = repo.commit("cambio del po").unwrap();
    repo.git(&["checkout", "-q", "main"]).unwrap();
    Caso {
        _repo: repo,
        root,
        project,
        head,
    }
}

fn forja(rama: &str, head: &str, autor: &str, yo: &str, estado: &str) -> FakeGitHub {
    let pr = json!({"number": 9, "state": estado, "draft": false, "title": "Arregla algo",
        "html_url": "https://github.com/o/app/pull/9", "user": {"login": autor},
        "base": {"ref": "main", "repo": {"full_name": "o/app"}},
        "head": {"ref": rama, "sha": head, "repo": {"full_name": "o/app"}}});
    FakeGitHub::default()
        .with("repo visto", Ok("o/app"))
        .with("repo view", Ok("o/app"))
        .with("api repos/o/app/pulls/9", Ok(&pr.to_string()))
        .with("api user", Ok(&json!({"login": yo}).to_string()))
}

fn correr(c: &Caso, sha: &str, buzon: &str, gh: &FakeGitHub) -> Result<String, String> {
    correr_con(c, sha, buzon, gh, None)
}

fn correr_con(
    c: &Caso,
    sha: &str,
    buzon: &str,
    gh: &FakeGitHub,
    ticket: Option<&str>,
) -> Result<String, String> {
    crear(&Propio {
        root: &c.root,
        project: &c.project,
        pr: 9,
        sha,
        ticket,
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
    use relay_engine_entrega::revisar_aplicar::{revisar, Revision};
    revisar(&Revision {
        root: &c.root,
        id,
        veredicto: "ok",
        motivo: "",
        causa: "",
        por,
        relay: Path::new("/no/existe/bin/relay"),
    })
}

/// REVISION-UNICA-PO: the PO's signature decides its own request, so its
/// `revisar ok` is no longer refused (accepted, never needed); a PM's too.
#[test]
fn the_po_and_a_pm_may_review_ok_the_own_request() {
    let c = caso("po/algo");
    let gh = forja("po/algo", &c.head, "dueno", "dueno", "open");
    let id = correr(&c, &c.head, "PO", &gh).unwrap();
    let fila = revisar_como(&c, &id, "PO").unwrap();
    assert_eq!(fila["veredicto"], "ok", "{fila}");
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
        ticket: None,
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
        ticket: None,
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

fn forja_con_lista(head: &str) -> FakeGitHub {
    let pr = json!({"number": 9, "state": "open", "draft": false, "title": "Arregla algo",
        "html_url": "https://github.com/o/app/pull/9", "user": {"login": "dueno"},
        "base": {"ref": "main", "repo": {"full_name": "o/app"}},
        "head": {"ref": "po/algo", "sha": head, "repo": {"full_name": "o/app"}}});
    forja("po/algo", head, "dueno", "dueno", "open").with(
        "api repos/o/app/pulls?state=open&base=main&per_page=100",
        Ok(&json!([[pr]]).to_string()),
    )
}

fn registrar_pr(c: &Caso, id: &str, head: &str, gh: &mut FakeGitHub) -> Result<Value, String> {
    let mut r = Registro {
        root: &c.root,
        request_id: id,
        pr: 9,
        sha: head,
        sin_rojo: None,
        candados_ok: None,
        firma: None,
        cupo: Value::Null,
        disco: relay_gate::tree::Disco::Fija {
            libre_gb: f64::INFINITY,
            min_gb: 0.0,
        },
        git: &GitCli,
        forja: gh,
        relay: Path::new("/no/existe/bin/relay"),
        entorno: &entorno(),
    };
    registrar(&mut r)
}

/// A new head on the PO's branch, the way the PO fixes a returned PR.
fn nuevo_head(c: &mut Caso) -> String {
    c._repo.git(&["checkout", "-q", "po/algo"]).unwrap();
    c._repo.write("a.txt", "tres\n").unwrap();
    let head = c._repo.commit("arreglo tras la devolución").unwrap();
    c._repo.git(&["checkout", "-q", "main"]).unwrap();
    head
}

/// Declares `[revisores]` with the two deciding lenses on the project.
fn con_revisores(c: &Caso) {
    let gestion = c.root.parent().unwrap();
    c._repo
        .write(
            ".agent-relay/proyecto.toml",
            &format!(
                "gestion = '{}'\nui = false\n[revisores]\nn = 2\n\
                 lentes = [\"inverso\", \"comportamiento\"]\n",
                gestion.display()
            ),
        )
        .unwrap();
}

/// Runs one outbox pass (the motor's event-scoped effects) over `c`.
fn pasar_efectos(c: &Caso) -> relay_avisos::drenar::Reporte {
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    relay_avisos::drenar::entregar_avisos(
        &base,
        &c.root,
        1_800_000_000,
        &relay_engine::efectos_motor::EfectosMotor::new(&c.root),
    )
    .unwrap()
}

fn dir_de(c: &Caso, id: &str) -> PathBuf {
    PathBuf::from(
        entrada(&c.root, id, &GitCli).unwrap()["directory"]
            .as_str()
            .unwrap(),
    )
}

fn cabeza_en(dir: &Path) -> String {
    use relay_git::arbol::Git;
    GitCli
        .correr(dir, &["rev-parse", "HEAD"])
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// Pending reviewer queue entries of `c` at `head`.
fn revisiones_en(c: &Caso, head: &str) -> Vec<Value> {
    relay_engine::revisores::entradas(&c.root)
        .iter()
        .filter(|e| e.data["head"] == json!(head) && e.suffix == ".json")
        .map(|e| e.data.clone())
        .collect()
}

/// REVISORES-PR-PROPIA (1): an own PR with `[revisores]` gets its two
/// reviews enqueued over a detached worktree created at the PR head, in
/// the directory the request already names.
#[test]
fn una_pr_propia_con_revisores_encola_sobre_un_worktree_detached_al_head() {
    use relay_git::arbol::Git;
    let c = caso("po/algo");
    con_revisores(&c);
    let mut gh = forja_con_lista(&c.head);
    let id = correr(&c, &c.head, "PO", &gh).unwrap();
    registrar_pr(&c, &id, &c.head.clone(), &mut gh).unwrap();
    let dir = dir_de(&c, &id);
    pasar_efectos(&c);
    assert!(dir.is_dir(), "la ronda crea el worktree en {dir:?}");
    assert_eq!(
        cabeza_en(&dir),
        c.head,
        "el worktree está en el head de la PR"
    );
    assert!(dir.join(".git").is_file(), "es un worktree vinculado");
    assert!(
        GitCli
            .correr(&dir, &["symbolic-ref", "-q", "HEAD"])
            .is_err(),
        "sin rama: detached"
    );
    assert_eq!(
        revisiones_en(&c, &c.head).len(),
        2,
        "quedan encoladas las dos revisiones sobre el head"
    );
}

/// REVISORES-PR-PROPIA: the launch check accepts the reviews of an own PR,
/// which has no board row, while a dev launch without a row stays refused.
/// Queued is not launched: both reviews of PR 2547 were refused here.
#[test]
fn the_launcher_accepts_the_reviews_of_an_own_pr_without_a_board_row() {
    use relay_engine::launch_check::check_launch;
    let c = caso("po/algo");
    con_revisores(&c);
    let gestion = tablero_con_ticket(&c);
    let mut gh = forja_con_lista(&c.head);
    let id = correr(&c, &c.head, "PO", &gh).unwrap();
    registrar_pr(&c, &id, &c.head.clone(), &mut gh).unwrap();
    pasar_efectos(&c);
    let reviews = revisiones_en(&c, &c.head);
    assert_eq!(reviews.len(), 2);
    for r in &reviews {
        assert_eq!(
            check_launch(
                &gestion,
                r["id"].as_str().unwrap(),
                r["ticket"].as_str(),
                false
            ),
            None,
            "{r}"
        );
    }
    assert!(
        check_launch(&gestion, &id, Some(&id), false).is_some(),
        "a dev launch without a row stays refused"
    );
}

/// REVISORES-PR-PROPIA (3): with a new head, the own worktree moves to
/// that head (discarding whatever a reviewer left in it) and the new
/// round reads the new head.
#[test]
fn un_head_nuevo_mueve_el_worktree_propio_y_la_ronda_lee_ese_head() {
    let mut c = caso("po/algo");
    con_revisores(&c);
    let mut gh = forja_con_lista(&c.head);
    let id = correr(&c, &c.head, "PO", &gh).unwrap();
    registrar_pr(&c, &id, &c.head.clone(), &mut gh).unwrap();
    let dir = dir_de(&c, &id);
    pasar_efectos(&c);
    // Whatever a reviewer left behind must not leak into the next round.
    if dir.is_dir() {
        std::fs::write(dir.join("a.txt"), "basura\n").unwrap();
        std::fs::write(dir.join("basura-suelta.txt"), "basura\n").unwrap();
    }
    let head2 = nuevo_head(&mut c);
    // The branch hop rebuilt the project's proyecto.toml from main, so
    // the uncommitted [revisores] declaration goes back on.
    con_revisores(&c);
    let mut gh2 = forja_con_lista(&head2);
    registrar_pr(&c, &id, &head2, &mut gh2).unwrap();
    pasar_efectos(&c);
    assert_eq!(cabeza_en(&dir), head2, "el worktree se movió al head nuevo");
    assert_eq!(
        std::fs::read_to_string(dir.join("a.txt"))
            .unwrap_or_default()
            .trim_end(),
        "tres",
        "los revisores leen el árbol del head nuevo, no el anterior"
    );
    assert!(
        !dir.join("basura-suelta.txt").exists(),
        "un archivo sin seguimiento de la ronda anterior no llega a la siguiente"
    );
    assert_eq!(
        revisiones_en(&c, &head2).len(),
        2,
        "la ronda nueva encola sobre el segundo head"
    );
}

/// REVISORES-PR-PROPIA (2): retiring the own request at a terminal
/// transition removes its detached worktree and leaves the supervisor's
/// local branch untouched.
#[test]
fn tras_retirar_el_pedido_propio_la_rama_del_supervisor_sigue() {
    let c = caso("po/algo");
    con_revisores(&c);
    c._repo.git(&["push", "-q", "origin", "po/algo"]).unwrap();
    let mut gh = forja_con_lista(&c.head);
    let id = correr(&c, &c.head, "PO", &gh).unwrap();
    registrar_pr(&c, &id, &c.head.clone(), &mut gh).unwrap();
    let dir = dir_de(&c, &id);
    pasar_efectos(&c);
    assert!(dir.is_dir(), "la ronda creó el worktree: {dir:?}");
    // The supervisor's own checkout holds the branch elsewhere: it is no
    // hold on this retire, and it survives it.
    let otro = dir.parent().unwrap().join("checkout-del-supervisor");
    let otro_s = otro.to_string_lossy().into_owned();
    c._repo
        .git(&["worktree", "add", "-q", &otro_s, "po/algo"])
        .unwrap();
    // A reviewer's loose file in the disposable worktree: it neither
    // keeps the worktree nor raises a notice.
    std::fs::write(dir.join("basura-suelta.txt"), "basura\n").unwrap();
    let puerto = relay_engine::recursos::puerto_real(&c.root);
    let retiro =
        relay_engine::recursos::retirar_de_transicion(&c.root, &id, &GitCli, Some(&puerto));
    assert!(
        retiro.linea.contains("worktree"),
        "el retiro nombró el worktree: {retiro:?}"
    );
    assert!(
        retiro.aviso.is_none(),
        "el archivo suelto del revisor no genera aviso: {retiro:?}"
    );
    assert!(!dir.exists(), "tras el retiro el worktree no existe");
    assert!(otro.is_dir(), "el checkout del supervisor sigue en pie");
    c._repo
        .git(&["rev-parse", "--verify", "refs/heads/po/algo"])
        .expect("la rama local del supervisor sigue");
}

/// Once its PR is in main, an own request whose reviewers got a worktree
/// closes through the one close and leaves no worktree behind. The round
/// used to leave the worktree unmarked and the close of PR 2548 answered
/// «metadata no coincide» forever.
#[test]
fn an_own_request_with_a_reviewers_worktree_closes_after_the_merge() {
    let c = caso("po/algo");
    con_revisores(&c);
    c._repo.git(&["push", "-q", "origin", "po/algo"]).unwrap();
    let mut gh = forja_con_lista(&c.head);
    let id = correr(&c, &c.head, "PO", &gh).unwrap();
    registrar_pr(&c, &id, &c.head.clone(), &mut gh).unwrap();
    let dir = dir_de(&c, &id);
    pasar_efectos(&c);
    assert!(dir.is_dir(), "the round created the worktree: {dir:?}");
    // What a reviewer leaves behind never holds the close.
    std::fs::write(dir.join("basura-suelta.txt"), "basura\n").unwrap();
    c._repo
        .git(&["push", "-q", "origin", "po/algo:main"])
        .unwrap();
    c._repo.git(&["fetch", "-q", "origin"]).unwrap();
    let hecho = relay_engine_motor::cierre::cerrar(&c.root, &id, &c.head, false).unwrap();
    assert_eq!(hecho["status"], json!("closed"), "{hecho}");
    assert!(!dir.exists(), "the close retired the reviewers' worktree");
}

/// The supervisor hears once that its own PR is in main, in a message that
/// wakes it; closing again says nothing new.
#[test]
fn an_own_pr_in_main_wakes_the_supervisor_once() {
    let c = caso("po/algo");
    c._repo.git(&["push", "-q", "origin", "po/algo"]).unwrap();
    let mut gh = forja_con_lista(&c.head);
    let id = correr(&c, &c.head, "PO", &gh).unwrap();
    registrar_pr(&c, &id, &c.head.clone(), &mut gh).unwrap();
    let integradas = || {
        relay_notify::mailbox::Mailbox::new(&c.root, "PO")
            .unwrap()
            .messages()
            .unwrap()
            .into_iter()
            .filter(|m| m.text.contains("entró a main"))
            .collect::<Vec<_>>()
    };
    assert!(
        integradas().is_empty(),
        "nothing is announced before the merge"
    );
    c._repo
        .git(&["push", "-q", "origin", "po/algo:main"])
        .unwrap();
    c._repo.git(&["fetch", "-q", "origin"]).unwrap();
    for _ in 0..2 {
        relay_engine_motor::cierre::cerrar(&c.root, &id, &c.head, false).unwrap();
        let avisos = integradas();
        assert_eq!(avisos.len(), 1, "{avisos:?}");
        assert!(avisos[0].text.starts_with("[aviso] PR #"), "{avisos:?}");
        assert!(avisos[0].text.contains(&id), "{avisos:?}");
        assert!(
            relay_avisos::ruteo::despierta(&avisos[0].text, &avisos[0].sender),
            "{avisos:?}"
        );
    }
}

/// Through the merge queue with the shared checkout left behind main, the
/// supervisor still gets one message, and it names the lagging checkout.
#[test]
fn an_own_pr_merged_with_a_lagging_checkout_sends_one_message() {
    let c = caso("po/algo");
    c._repo.git(&["push", "-q", "origin", "po/algo"]).unwrap();
    let mut gh = forja_con_lista(&c.head);
    let id = correr(&c, &c.head, "PO", &gh).unwrap();
    registrar_pr(&c, &id, &c.head.clone(), &mut gh).unwrap();
    c._repo
        .git(&["push", "-q", "origin", "po/algo:main"])
        .unwrap();
    // An uncommitted change on the file the merge brings: git refuses the
    // fast-forward and the checkout stays behind.
    std::fs::write(c.project.join("a.txt"), "sin commitear\n").unwrap();
    let mensajes = || {
        relay_notify::mailbox::Mailbox::new(&c.root, "PO")
            .unwrap()
            .messages()
            .unwrap()
    };
    let antes = mensajes().len();
    let merge = relay_engine_motor::tras_merge::Merge::nuevo(&id, 7, &c.head, None);
    relay_engine_motor::tras_merge::cerrar_tras_merge(&c.root, &merge).unwrap();
    let nuevos = mensajes().split_off(antes);
    assert_eq!(nuevos.len(), 1, "{nuevos:?}");
    assert!(nuevos[0].text.contains("entró a main"), "{nuevos:?}");
    assert!(nuevos[0].text.contains("sin sincronizar"), "{nuevos:?}");
}

/// REVISORES-PR-PROPIA (4): when the detached worktree cannot be created,
/// the supervisor gets one notice with the motive, per head, even when
/// the pass repeats.
#[test]
fn si_no_se_puede_crear_el_worktree_el_supervisor_recibe_un_aviso_por_head() {
    let c = caso("po/algo");
    con_revisores(&c);
    let mut gh = forja_con_lista(&c.head);
    let id = correr(&c, &c.head, "PO", &gh).unwrap();
    registrar_pr(&c, &id, &c.head.clone(), &mut gh).unwrap();
    let dir = dir_de(&c, &id);
    // A regular file where the worktree must go: `git worktree add` fails.
    std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
    std::fs::write(&dir, "bloqueo").unwrap();
    pasar_efectos(&c);
    pasar_efectos(&c);
    let texto = std::fs::read_to_string(c.root.join("PO.md")).unwrap_or_default();
    assert_eq!(
        texto.matches("no se encoló la ronda").count(),
        1,
        "un solo aviso aunque la pasada se repita: {texto}"
    );
    assert!(texto.contains(&c.head), "el aviso nombra el head: {texto}");
    assert!(
        texto.contains("worktree"),
        "el aviso trae el motivo: {texto}"
    );
    assert!(
        revisiones_en(&c, &c.head).is_empty(),
        "sin worktree no se encola ninguna revisión"
    );
}

/// A PM returns the PO's own PR (its receipt goes `superseded`); after the
/// fix, `--pedido-propio` mints the next attempt of the same line, which
/// `registrar-pr` takes and `aprobar`/`mergear` find. The returned one is
/// never read again.
#[test]
fn a_returned_own_pr_gets_a_new_attempt_for_the_new_head() {
    use relay_engine_entrega::revisar_aplicar::{revisar, Revision};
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

fn entorno() -> EntornoFalso {
    EntornoFalso {
        destinos: vec!["PO".to_string()],
        cuando: "2026-12-17T12:00:00-03:00".to_string(),
        ..EntornoFalso::default()
    }
}

/// No git: nothing is on main unless its receipt is closed.
struct SinMain;

impl relay_engine::proyeccion::Diffs for SinMain {
    fn nombres(&self, _repo: &str, _rango: &str) -> Vec<String> {
        Vec::new()
    }
    fn trabajo(&self, _dir: &str) -> Vec<String> {
        Vec::new()
    }
    fn is_on_main(&self, _repo: &str, _sha: &str) -> bool {
        false
    }
}

const TICKET: &str = "T-UNO";

/// The gestion of `c` with one pending ticket, `T-UNO`, on the lane of `PM-a`.
fn tablero_con_ticket(c: &Caso) -> PathBuf {
    let gestion = c.root.parent().unwrap().to_path_buf();
    std::fs::write(c.root.join("PM-a.md"), "").unwrap();
    let epica = gestion.join("epic-x");
    std::fs::create_dir_all(epica.join("tickets")).unwrap();
    std::fs::write(
        epica.join("tickets").join(format!("{TICKET}.md")),
        format!("# {TICKET}\n\nclase: mejora\n"),
    )
    .unwrap();
    std::fs::write(
        epica.join("STATUS.md"),
        format!(
            "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
             |---|---|---|---|---|---|---|\n\
             | {TICKET} | pm/a |  | pending |  |  |  |\n"
        ),
    )
    .unwrap();
    gestion
}

/// Whether the launcher would offer `ticket` now (a row with no motive).
fn se_ofrece(gestion: &Path, ticket: &str) -> bool {
    let entrada = relay_engine::proyeccion::Entrada {
        gestion,
        casa: None,
        ahora_min: None,
        estados: None,
    };
    relay_engine::lanzables::evaluar(&relay_engine::proyeccion::leer(&entrada, &SinMain))
        .iter()
        .any(|f| f.ticket == ticket && f.motivo.is_none())
}

fn cerrado(base: &rusqlite::Connection, id: &str) -> bool {
    base.query_row(
        "SELECT cerrada_ts IS NOT NULL FROM compromiso WHERE id = ?1",
        [id],
        |f| f.get(0),
    )
    .unwrap()
}

/// PEDIDO-PROPIO-CON-TICKET (audit cases 3 and 6): a PO's own PR that
/// implements a ticket is that ticket's request. While the PR is open the
/// launcher does not offer the ticket again; its `Cerrado` closes the
/// commitments on the ticket, integrates it and derives its row closed.
#[test]
fn an_own_pr_with_a_ticket_is_that_tickets_request_until_it_closes() {
    let c = caso("po/algo");
    let gestion = tablero_con_ticket(&c);
    assert!(se_ofrece(&gestion, TICKET), "launchable before the PR");
    let gh = forja("po/algo", &c.head, "dueno", "dueno", "open");
    let id = correr_con(&c, &c.head, "PO", &gh, Some(TICKET)).unwrap();
    // Named like any launched request of the ticket: the prefix is the ticket.
    assert_eq!(
        relay_core::ticket_id::ticket_de_pedido(&id).as_deref(),
        Some(TICKET),
        "{id}"
    );
    let e = entrada(&c.root, &id, &GitCli).unwrap();
    assert_eq!(e["ticket"], json!(TICKET), "{e}");
    assert!(
        !se_ofrece(&gestion, TICKET),
        "the open own PR must keep {TICKET} out of the launcher"
    );

    let db = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let objeto = format!("ticket:{TICKET}");
    for (para, mid) in [("PO", "M-ticket"), ("PM-a", "espera-dep:T-UNO")] {
        relay_log::compromiso::abrir(
            &db,
            para,
            mid,
            "motor",
            "2026-12-17 12:00 +0000",
            Some(&objeto),
            relay_log::compromiso::PLAZO_SECS,
        )
        .unwrap();
    }
    // The close `cerrar` writes: the integration verified, then the receipt
    // goes `closed`, which records `Cerrado`.
    use relay_request::recibo_escritor::{actualizar, Cambio};
    let mut verificado = serde_json::Map::new();
    verificado.insert("verified".into(), json!(c.head));
    let pasos = [
        Cambio {
            datos: verificado,
            ..Cambio::default()
        },
        Cambio {
            a: Some("closed".to_string()),
            ..Cambio::default()
        },
    ];
    for cambio in &pasos {
        actualizar(&c.root, &id, cambio, "cerrar").unwrap();
    }
    for mid in ["M-ticket", "espera-dep:T-UNO"] {
        assert!(cerrado(&db, mid), "{mid} stays open after Cerrado");
    }
    assert_eq!(
        relay_log::compromiso::ticket_integrado(&db, TICKET).unwrap(),
        Some(id.clone())
    );
    let tablero = relay_engine::tablero::tablero_de(&gestion);
    let derivado: Vec<(String, String)> = relay_engine::tablero::diferencias(&gestion, &tablero)
        .into_iter()
        .map(|(_, t, _, d, _)| (t, d))
        .collect();
    assert!(
        derivado.contains(&(TICKET.to_string(), "closed".to_string())),
        "{derivado:?}"
    );
}

/// Without `--ticket` nothing changes: the request is its own line `PO-<pr>`
/// and leaves every ticket of the board alone.
#[test]
fn an_own_pr_without_a_ticket_leaves_the_board_alone() {
    let c = caso("po/algo");
    let gestion = tablero_con_ticket(&c);
    let gh = forja("po/algo", &c.head, "dueno", "dueno", "open");
    let id = correr(&c, &c.head, "PO", &gh).unwrap();
    assert_eq!(id, pedido_de(9));
    assert!(se_ofrece(&gestion, TICKET));
}

/// A returned own PR with a ticket gets its next attempt in the same line,
/// still on the ticket; a ticket name that is not an id is refused.
#[test]
fn a_returned_own_pr_with_a_ticket_keeps_its_line_and_ticket() {
    use relay_engine_entrega::revisar_aplicar::{revisar, Revision};
    let mut c = caso("po/algo");
    tablero_con_ticket(&c);
    let mut gh = forja_con_lista(&c.head);
    let primero = correr_con(&c, &c.head, "PO", &gh, Some(TICKET)).unwrap();
    registrar_pr(&c, &primero, &c.head.clone(), &mut gh).unwrap();
    revisar(&Revision {
        root: &c.root,
        id: &primero,
        veredicto: "devuelve",
        motivo: "falta un caso",
        causa: "rojo-dev",
        por: "PM-nucleo",
        relay: Path::new("/no/existe/bin/relay"),
    })
    .unwrap();
    let head = nuevo_head(&mut c);
    let gh = forja_con_lista(&head);
    let segundo = correr_con(&c, &head, "PO", &gh, Some(TICKET)).unwrap();
    assert_eq!(segundo, format!("{primero}-1"));
    let e = entrada(&c.root, &segundo, &GitCli).unwrap();
    assert_eq!(e["ticket"], json!(TICKET), "{e}");
    assert_eq!(e["retry"], json!(true), "{e}");
    assert_eq!(
        correr_con(&c, &head, "PO", &gh, Some(TICKET)).unwrap(),
        segundo
    );

    let otro = caso("po/algo");
    let gh = forja("po/algo", &otro.head, "dueno", "dueno", "open");
    let e = correr_con(&otro, &otro.head, "PO", &gh, Some("no es id")).unwrap_err();
    assert!(e.contains("--ticket"), "{e}");
    assert!(relay_log::launches_at(&otro.root).is_empty());
}
