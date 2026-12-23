//! DEPENDIENTE-SE-LANZA-SOLO: an order whose predecessor is open is queued
//! (not blocked, no notice); the one launch check releases it when the
//! predecessor closes, and a discarded one keeps it queued and asks the
//! supervisor once.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_engine::lanzador::elegir::Candidato;
use relay_engine::lanzador::encolar::{encolar, Pedido, Puerto};
use relay_engine::lanzador::uno::Tick;
use relay_engine_motor::lanzador::tick_real::TickReal;
use relay_git::arbol::GitCli;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// No harness can be observed: the queue decisions never ask one.
struct Caido;

impl Puerto for Caido {
    fn corriendo(&self, _: &Value) -> Option<bool> {
        None
    }
    fn estado(&self, _: &str) -> Option<&'static str> {
        None
    }
    fn turno_ok(&self, _: &str) -> bool {
        false
    }
}

struct Mundo {
    _d: tempfile::TempDir,
    gestion: PathBuf,
    root: PathBuf,
    project: PathBuf,
    prompt: PathBuf,
}

fn mundo() -> Mundo {
    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let (project, gestion) = (base.join("app"), base.join("gestion"));
    let root = gestion.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::write(
        project.join(".agent-relay/local.toml"),
        format!("gestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    std::fs::create_dir_all(gestion.join("epic-x/tickets")).unwrap();
    for t in ["A", "B"] {
        std::fs::write(
            gestion.join(format!("epic-x/tickets/{t}.md")),
            format!("# {t}\n"),
        )
        .unwrap();
    }
    let prompt = gestion.join("B-prompt.md");
    std::fs::write(&prompt, "TO: dev-B\n\nhaz B\n").unwrap();
    let m = Mundo {
        _d: d,
        gestion,
        root,
        project,
        prompt,
    };
    status(&m, "pending", "depende: A", "—");
    m
}

/// The board: A's state, B's dependency cell and B's note.
fn status(m: &Mundo, a: &str, b_dep: &str, b_nota: &str) {
    std::fs::write(
        m.gestion.join("epic-x/STATUS.md"),
        format!(
            "| Ticket | PM | Depende | Estado | Nota | Archivo | Actualizado |\n\
             |---|---|---|---|---|---|---|\n\
             | A primero | PM-x | — | {a} 2026-12-20 | — | epic-x/tickets/A.md | 2026-12-20 |\n\
             | B después | PM-x | {b_dep} | pending 2026-12-20 | {b_nota} | epic-x/tickets/B.md | 2026-12-20 |\n"
        ),
    )
    .unwrap();
}

/// Enqueues B and returns its request id.
fn encolar_b(m: &Mundo) -> String {
    let q = Pedido {
        root: &m.root,
        ticket: "B",
        prompt: m.prompt.to_str().unwrap(),
        sender: None,
        retry: false,
        cause: None,
        retry_sha: None,
        project: m.project.to_str(),
        harness: None,
        modelo: None,
        rework: None,
    };
    encolar(&q, &Caido).expect("queued")
}

/// A `waiting` decision over the real board, as the tick runs it.
fn decidir(m: &Mundo, id: &str) -> bool {
    let git = GitCli;
    let mut t = TickReal {
        root: &m.root,
        gestion: m.gestion.clone(),
        project: Some(m.project.clone()),
        relay: None,
        git: &git,
        tienda: None,
        candado: None,
        candado_maquina: None,
        candado_ms: 0,
    };
    let entrada = relay_log::queue_entry_at(&m.root, id).expect("queue entry");
    let mut c = Candidato::nuevo(entrada.path, entrada.data);
    Tick::waiting(&mut t, &mut c)
}

/// A receipt of `ticket` in `status`, as a delivery file.
fn recibo(root: &Path, ticket: &str, status: &str) {
    let id = format!("{ticket}--PM-x--20261220000000-1");
    std::fs::write(
        root.join(".lanzar").join(format!("{id}.delivery")),
        serde_json::json!({"id": id, "ticket": ticket, "status": status}).to_string(),
    )
    .unwrap();
}

/// A receipt of `ticket` under its own id: the attempt chain of one ticket.
fn recibo_con(root: &Path, id: &str, ticket: &str, status: &str) {
    std::fs::write(
        root.join(".lanzar").join(format!("{id}.delivery")),
        serde_json::json!({"id": id, "ticket": ticket, "status": status}).to_string(),
    )
    .unwrap();
}

/// A review request of `ticket` in the queue, as `revisores::encolar` writes
/// it (`REV-<pedido>--<head>--<lente>`, ticket of the reviewed order).
fn encolar_revision(m: &Mundo, ticket: &str) -> String {
    let id = format!("REV-{ticket}--0123456789ab--inverso");
    std::fs::write(
        m.root.join(".lanzar").join(format!("{id}.json")),
        serde_json::json!({"id": id, "rol": "revisor", "ticket": ticket, "status": "pending"})
            .to_string(),
    )
    .unwrap();
    id
}

fn mensajes(root: &Path, buzon: &str) -> Vec<String> {
    relay_notify::mailbox::Mailbox::new(root, buzon)
        .unwrap()
        .messages()
        .unwrap()
        .into_iter()
        .map(|m| m.text)
        .collect()
}

/// C1: lanzar B while A is open queues it with no notice; A's `Cerrado`
/// releases it on the next pass.
#[test]
fn an_open_predecessor_queues_and_a_closed_one_releases() {
    let m = mundo();
    let id = encolar_b(&m);
    assert!(decidir(&m, &id), "A open: B waits");
    assert!(
        mensajes(&m.root, "PO").is_empty(),
        "no message while waiting"
    );
    recibo(&m.root, "A", "closed");
    assert!(!decidir(&m, &id), "A closed: B is released");
    assert!(mensajes(&m.root, "PO").is_empty(), "still no message");
}

/// LANZAR-RESPETA-ESPERA: a hold written on the row after queueing never
/// refuses the queued order; its predecessor alone releases it.
#[test]
fn a_hold_added_later_does_not_refuse_a_queued_order() {
    let m = mundo();
    let id = encolar_b(&m);
    status(&m, "pending", "depende: A; espera: merge:#12", "NO lanzar");
    assert!(decidir(&m, &id), "A open: B still waits");
    recibo(&m.root, "A", "closed");
    assert!(!decidir(&m, &id), "A closed: B is released");
    assert_eq!(
        relay_engine::launch_check::rechazo_de_pedido(&m.gestion, &id, Some("B"), false),
        None
    );
}

/// C2: a discarded predecessor keeps B queued and one `[decisión]` names it.
#[test]
fn a_discarded_predecessor_keeps_the_order_and_asks_once() {
    let m = mundo();
    let id = encolar_b(&m);
    assert!(decidir(&m, &id));
    recibo(&m.root, "A", "discarded");
    assert!(decidir(&m, &id), "discarded: B stays queued");
    let avisos = mensajes(&m.root, "PO");
    assert_eq!(avisos.len(), 1, "{avisos:?}");
    assert!(avisos[0].starts_with("[decisión]"), "{}", avisos[0]);
    assert!(avisos[0].contains('B'), "{}", avisos[0]);
    assert!(decidir(&m, &id), "still queued");
    assert_eq!(mensajes(&m.root, "PO").len(), 1, "one decision, never two");
    let entrada = relay_log::queue_entry_at(&m.root, &id).expect("queue entry");
    assert_eq!(
        entrada.data["wait_notice"], "A",
        "the notice is recorded on the order, not only in the mailbox"
    );
}

/// The board words a waiting order as its dependency, not as an open request:
/// that is the `espera-dep` wait the supervisor sees.
#[test]
fn a_waiting_order_reads_as_its_dependency_on_the_board() {
    use relay_engine::proyeccion::Entrada;
    let m = mundo();
    encolar_b(&m);
    let entrada = Entrada {
        gestion: &m.gestion,
        casa: None,
        ahora_min: None,
        estados: None,
    };
    let filas = relay_engine::proyeccion::lanzables(&entrada);
    let b = filas.iter().find(|f| f.ticket == "B").expect("B listed");
    assert_eq!(b.motivo.as_deref(), Some("dependencia abierta: A"));
}

/// A predecessor id with no row anywhere is a typo: the order is not kept
/// waiting, it falls through to the usual launch refusal with its message.
#[test]
fn a_missing_predecessor_is_refused_with_its_message() {
    let m = mundo();
    status(&m, "pending", "depende: NOPE", "—");
    let id = encolar_b(&m);
    assert!(!decidir(&m, &id), "a typo is not a wait");
    assert_eq!(
        relay_engine::launch_check::rechazo_de_pedido(&m.gestion, "B", Some("B"), false)
            .map(|r| r.mensaje("B")),
        Some("dependencia inexistente NOPE: corrige la fila".to_string())
    );
}

/// A `dropped` predecessor is closed for the launch: the order launches.
#[test]
fn a_dropped_predecessor_launches() {
    let m = mundo();
    status(&m, "dropped", "depende: A", "—");
    let id = encolar_b(&m);
    assert!(!decidir(&m, &id), "dropped A: B is free");
    assert!(mensajes(&m.root, "PO").is_empty(), "no decision");
}

/// A row citing an owner exception admits the open predecessor: the order
/// launches like `rechazo_de_pedido` says.
#[test]
fn an_owner_exception_launches() {
    let m = mundo();
    status(&m, "pending", "depende: A", "[decisión-dueño] M-1");
    let id = encolar_b(&m);
    assert!(!decidir(&m, &id), "the exception admits A");
    assert!(mensajes(&m.root, "PO").is_empty(), "no decision");
}

/// A decision whose send failed is retried on the next pass: the mark is
/// written only after a successful send.
#[test]
fn a_failed_decision_is_retried_on_the_next_pass() {
    let m = mundo();
    let id = encolar_b(&m);
    assert!(decidir(&m, &id));
    recibo(&m.root, "A", "discarded");
    // The mailbox lock cannot be opened: the send fails.
    std::fs::create_dir_all(m.root.join(".relay/PO.lock")).unwrap();
    assert!(decidir(&m, &id), "still waiting");
    let entrada = relay_log::queue_entry_at(&m.root, &id).expect("queue entry");
    assert!(
        entrada.data.get("wait_notice").is_none(),
        "a failed send leaves no mark"
    );
    std::fs::remove_dir(m.root.join(".relay/PO.lock")).unwrap();
    assert!(decidir(&m, &id), "still waiting");
    let entrada = relay_log::queue_entry_at(&m.root, &id).expect("queue entry");
    assert_eq!(entrada.data["wait_notice"], "A", "the retry marked it");
    assert_eq!(mensajes(&m.root, "PO").len(), 1, "one decision after retry");
}

/// REVISOR-SIN-DEPENDENCIA: Depende orders the dev launch, not the review of
/// a delivery that already exists. The dev of B waits on A; B's reviewers do
/// not.
#[test]
fn a_reviewer_launches_while_the_dev_of_the_same_ticket_waits() {
    let m = mundo();
    let dev = encolar_b(&m);
    recibo(&m.root, "B", "delivered");
    assert!(decidir(&m, &dev), "the dev of B waits on A");
    let rev = encolar_revision(&m, "B");
    assert!(!decidir(&m, &rev), "the review of B never waits on A");
}

/// REVISOR-SIN-DEPENDENCIA: the last attempt decides. Part 1 of A was
/// delivered and part 2 discarded: the wait stays and the supervisor is
/// asked. The all-receipts rule hid the discard behind the delivered part.
#[test]
fn a_discarded_last_attempt_asks_after_a_delivered_one() {
    let m = mundo();
    let id = encolar_b(&m);
    recibo_con(&m.root, "A--PM-x--20261220000000-1", "A", "delivered");
    recibo_con(&m.root, "A--PM-x--20261220010000-2", "A", "discarded");
    assert!(decidir(&m, &id), "a discarded last attempt keeps it queued");
    let avisos = mensajes(&m.root, "PO");
    assert_eq!(avisos.len(), 1, "{avisos:?}");
    assert!(avisos[0].starts_with("[decisión]"), "{}", avisos[0]);
}

/// The other chain is not a discard: an attempt discarded before a delivery
/// that came after it.
#[test]
fn a_delivery_after_a_discarded_attempt_is_not_a_discard() {
    let m = mundo();
    let id = encolar_b(&m);
    recibo_con(&m.root, "A--PM-x--20261220000000-1", "A", "discarded");
    recibo_con(&m.root, "A--PM-x--20261220010000-2", "A", "delivered");
    assert!(decidir(&m, &id));
    assert!(
        mensajes(&m.root, "PO").is_empty(),
        "the latest attempt is a delivery, not a discard"
    );
}

/// AVISO-DESCARTE-FALSO: a duplicate order of A is discarded while its other
/// order still runs: nothing to decide. Once that one is discarded too, one
/// decision goes out, once.
#[test]
fn a_discarded_duplicate_asks_only_when_no_other_order_is_open() {
    let m = mundo();
    let id = encolar_b(&m);
    let abierto = "A--PM-x--20261220000000-1";
    std::fs::write(
        m.root.join(".lanzar/log"),
        format!(
            "{}\n",
            serde_json::json!({"id": abierto, "ticket": "A", "pm": "PM-x", "session": "ses-1"})
        ),
    )
    .unwrap();
    recibo_con(&m.root, abierto, "A", "lanzado");
    recibo_con(&m.root, "A--PM-x--20261220010000-2", "A", "discarded");
    assert!(decidir(&m, &id), "A still runs: B waits");
    assert!(
        mensajes(&m.root, "PO").is_empty(),
        "the other order of A is open"
    );
    recibo_con(&m.root, abierto, "A", "discarded");
    assert!(decidir(&m, &id), "no order of A is left: B stays queued");
    assert!(decidir(&m, &id));
    assert_eq!(mensajes(&m.root, "PO").len(), 1, "one decision, once");
}
