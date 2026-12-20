//! DEPENDIENTE-SE-LANZA-SOLO: an order whose predecessor is open is queued
//! (not blocked, no notice); a closed predecessor releases it, a discarded
//! one keeps it queued and asks the supervisor once.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_engine::lanzador::elegir::Candidato;
use relay_engine::lanzador::encolar::{encolar, waiting_in_queue, Pedido, Puerto};
use relay_engine::lanzador::tick_real::TickReal;
use relay_engine::lanzador::uno::Tick;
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

const HEAD: &str = "| Ticket | PM | Depende | Estado | Nota | Archivo | Actualizado |\n\
                    |---|---|---|---|---|---|---|\n\
                    | A primero | PM-x | — | pending 2026-12-20 | — | epic-x/tickets/A.md | 2026-12-20 |\n\
                    | B después | PM-x | depende: A | pending 2026-12-20 | — | epic-x/tickets/B.md | 2026-12-20 |\n";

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
    std::fs::write(gestion.join("epic-x/STATUS.md"), HEAD).unwrap();
    for t in ["A", "B"] {
        std::fs::write(
            gestion.join(format!("epic-x/tickets/{t}.md")),
            format!("# {t}\n"),
        )
        .unwrap();
    }
    let prompt = gestion.join("B-prompt.md");
    std::fs::write(&prompt, "TO: dev-B\n\nhaz B\n").unwrap();
    Mundo {
        _d: d,
        gestion,
        root,
        project,
        prompt,
    }
}

/// Enqueues B while A is open and returns its request id.
fn encolar_b(m: &Mundo) -> String {
    let q = Pedido {
        root: &m.root,
        pm: None,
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
    assert_eq!(waiting_in_queue(&m.root, &id), vec!["A".to_string()]);
    assert!(decidir(&m, &id), "A open: B waits");
    assert!(
        mensajes(&m.root, "PO").is_empty(),
        "no message while waiting"
    );
    assert_eq!(
        waiting_in_queue(&m.root, &id),
        vec!["A".to_string()],
        "still recorded"
    );
    recibo(&m.root, "A", "closed");
    assert!(!decidir(&m, &id), "A closed: B is released");
    assert!(waiting_in_queue(&m.root, &id).is_empty(), "wait cleared");
    assert!(mensajes(&m.root, "PO").is_empty(), "still no message");
}

/// C2: a discarded predecessor keeps B queued and one `[decisión]` names it.
#[test]
fn a_discarded_predecessor_keeps_the_order_and_asks_once() {
    let m = mundo();
    let id = encolar_b(&m);
    assert!(decidir(&m, &id));
    recibo(&m.root, "A", "discarded");
    assert!(decidir(&m, &id), "discarded: B stays queued");
    assert_eq!(waiting_in_queue(&m.root, &id), vec!["A".to_string()]);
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
    let memo = m.gestion.join(".relay-memo");
    std::fs::create_dir_all(&memo).unwrap();
    let entrada = Entrada {
        gestion: &m.gestion,
        casa: None,
        ahora_min: None,
        ahora_epoch: None,
        memo_dir: &memo,
        estados: None,
    };
    let filas = relay_engine::proyeccion::lanzables(&entrada);
    let b = filas.iter().find(|f| f.ticket == "B").expect("B listed");
    assert_eq!(b.motivo.as_deref(), Some("dependencia abierta: A"));
}
