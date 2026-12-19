//! ESPERA-PO-REAL: the «waiting on PO» notice fires only when the pending
//! action is really the PO's: a registered PR with no technical signature
//! on the current head and no open PO encargo on it. A signed head
//! (`Firmada`, merge queued in `EnColaMerge`) waits on the gate — nobody
//! is paged; an open PO encargo on the PR, or another live pedido of the
//! same ticket, waits on the PM — the PM keeps its push, never the PO.
//! The positive case (unsigned head, no encargo, no sibling) still pages
//! the PO.
//!
//! Through the API that already exists: `registrar_recibo` walks each
//! pedido to its machine state, typed `Firmada`/`EncoladaMerge` events
//! sign and queue it, and `espera_po_vivo` answers whether the PO waits.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::estado::Fase;
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{PedidoId, Sha};

const TICKET: &str = "T-1";
const PEDIDO: &str = "T-1--PM-x--1";
const REWORK: &str = "T-1--PM-x--2";
const PR: u64 = 1288;
const BASE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const CUANDO: &str = "2026-12-01 12:00 +0000";
const TS: &str = "2026-12-12T00:00:00Z";
const PO: &str = "PO";
const TITULAR: &str = "PM-x";
const OBJETO: &str = "ticket:T-1";

fn base(inbox: &std::path::Path) -> rusqlite::Connection {
    std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
    relay_log::conectar(&relay_log::ruta_db(inbox)).unwrap()
}

fn pedido_id(id: &str) -> PedidoId {
    PedidoId::nuevo(id).unwrap()
}

fn actor() -> Actor {
    Actor::nuevo(TITULAR).unwrap()
}

fn en() -> Instante {
    Instante::nuevo(TS).unwrap()
}

fn sha(head: &str) -> Sha {
    Sha::nuevo(head).unwrap()
}

/// The receipt walk to a real `PrAbierta` state: pending → lanzado →
/// delivered → verified → the PR document. The stored receipt row keeps
/// the legacy `delivered` status; only the pedidos projection tells the
/// machine state apart.
fn camina_a_pr_abierta(
    base: &mut rusqlite::Connection,
    inbox: &std::path::Path,
    pedido: &str,
    head: &str,
    marca: &str,
) {
    let id = pedido_id(pedido);
    let ruta = inbox
        .join(".lanzar")
        .join(format!("{pedido}.delivery"))
        .to_string_lossy()
        .into_owned();
    let pasos = [
        serde_json::json!({"status": "pending"}),
        serde_json::json!({"status": "lanzado"}),
        serde_json::json!({"status": "delivered"}),
        serde_json::json!({"status": "verified"}),
        serde_json::json!({"status": "delivered", "pr": PR, "pr_head": head}),
    ];
    for (n, mut doc) in pasos.into_iter().enumerate() {
        doc["ticket"] = serde_json::json!(TICKET);
        doc["branch"] = serde_json::json!(format!("dev/{pedido}"));
        doc["base"] = serde_json::json!(BASE);
        doc["intento"] = serde_json::json!("I-1");
        doc["session"] = serde_json::json!("ses-1");
        doc["commit"] = serde_json::json!(BASE);
        doc["por"] = serde_json::json!("test");
        doc["_ruta"] = serde_json::json!(ruta);
        relay_log::registrar_recibo(base, inbox, &id, &doc, TS, "test", &format!("{marca}-{n}"))
            .unwrap();
    }
    let proyectado = relay_log::proyeccion::leer(base, &id)
        .unwrap()
        .expect("projection exists");
    assert_eq!(proyectado.estado().fase(), Fase::PrAbierta);
    assert_eq!(proyectado.pr().map(|n| n.get()), Some(PR));
}

/// The PO's return on the ticket, as an open `[encargo]` the PO sent
/// (M-3826 over #1801): owed by the PM, still without an answer.
fn encargo_po(base: &rusqlite::Connection) {
    relay_log::compromiso::abrir(
        base,
        TITULAR,
        "M-3826",
        PO,
        CUANDO,
        Some(OBJETO),
        relay_log::compromiso::PLAZO_SECS,
    )
    .unwrap();
}

/// A live rework pedido of the same ticket: launched, still working.
fn rework_vivo(base: &mut rusqlite::Connection, inbox: &std::path::Path) {
    let id = pedido_id(REWORK);
    let ruta = inbox
        .join(".lanzar")
        .join(format!("{REWORK}.delivery"))
        .to_string_lossy()
        .into_owned();
    for (n, estado) in ["pending", "lanzado"].into_iter().enumerate() {
        let doc = serde_json::json!({
            "ticket": TICKET, "branch": format!("dev/{REWORK}"),
            "base": BASE, "intento": "I-1", "session": "ses-9",
            "status": estado, "commit": BASE, "por": "test",
            "_ruta": ruta,
        });
        relay_log::registrar_recibo(base, inbox, &id, &doc, TS, "test", &format!("w-{n}")).unwrap();
    }
    let proyectado = relay_log::proyeccion::leer(base, &id)
        .unwrap()
        .expect("projection exists");
    assert!(
        !matches!(
            proyectado.estado().fase(),
            Fase::Mergeado | Fase::Cerrado | Fase::Descartado
        ),
        "the rework stays live: {:?}",
        proyectado.estado()
    );
}

fn espera(base: &rusqlite::Connection) -> Option<String> {
    relay_avisos::siguiente::espera_po_vivo(base, TITULAR, OBJETO, PO)
}

/// M-18378/M-18385 style: the PR is signed and queued in `EnColaMerge`.
/// The wait belongs to the gate — the PO is never paged.
#[test]
fn firmada_y_encolada_guarda_silencio() {
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path();
    let mut db = base(inbox);
    camina_a_pr_abierta(&mut db, inbox, PEDIDO, HEAD, "r");
    let id = pedido_id(PEDIDO);
    relay_log::registrar(
        &mut db,
        &Evento::Firmada {
            pedido: id.clone(),
            head: sha(HEAD),
            actor: actor(),
            en: en(),
            harness: None,
            sesion: None,
            nota: None,
        },
        "firma-test",
        None,
    )
    .unwrap();
    relay_log::registrar(
        &mut db,
        &Evento::EncoladaMerge {
            pedido: id.clone(),
            actor: actor(),
            en: en(),
        },
        "encola-test",
        None,
    )
    .unwrap();
    let proyectado = relay_log::proyeccion::leer(&db, &id)
        .unwrap()
        .expect("projection exists");
    assert_eq!(proyectado.estado().fase(), Fase::EnColaMerge);
    assert_eq!(espera(&db), None, "a queued merge pages nobody");
}

/// A signed head that is not queued yet also waits off the PO: the
/// signature is already in, merging is the PM's step, never a PO page.
#[test]
fn firmada_sin_encolar_no_avisa_al_po() {
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path();
    let mut db = base(inbox);
    camina_a_pr_abierta(&mut db, inbox, PEDIDO, HEAD, "r");
    let id = pedido_id(PEDIDO);
    relay_log::registrar(
        &mut db,
        &Evento::Firmada {
            pedido: id.clone(),
            head: sha(HEAD),
            actor: actor(),
            en: en(),
            harness: None,
            sesion: None,
            nota: None,
        },
        "firma-test",
        None,
    )
    .unwrap();
    let proyectado = relay_log::proyeccion::leer(&db, &id)
        .unwrap()
        .expect("projection exists");
    assert_eq!(proyectado.estado().fase(), Fase::Approved);
    assert_eq!(espera(&db), None, "a signed head never pages the PO");
}

/// M-18389 style: `PrAbierta`, but the PO already returned it with an
/// open encargo and a live rework pedido exists. The wait belongs to the
/// PM — the holder keeps its push, the PO is never paged.
#[test]
fn devuelta_con_encargo_y_rework_avisa_al_pm_no_al_po() {
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path();
    let mut db = base(inbox);
    camina_a_pr_abierta(&mut db, inbox, PEDIDO, HEAD, "r");
    encargo_po(&db);
    rework_vivo(&mut db, inbox);
    assert_eq!(espera(&db), None, "the PO is never paged on a return");
    let hechos = relay_avisos::siguiente::Hechos {
        waiting_po: espera(&db),
        ..Default::default()
    };
    assert!(
        !matches!(
            relay_avisos::siguiente::siguiente(Some(OBJETO), &hechos),
            relay_avisos::siguiente::Accion::WaitingPo { .. }
        ),
        "the holder is not silenced: the wait stays with the PM"
    );
}

/// The positive case: an unsigned head with no open PO encargo and no
/// other live pedido still pages the PO with the PR detail.
#[test]
fn pr_sin_firma_y_sin_encargo_avisa_al_po() {
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path();
    let mut db = base(inbox);
    camina_a_pr_abierta(&mut db, inbox, PEDIDO, HEAD, "r");
    let detalle = espera(&db).expect("the PO waits on an unsigned head");
    assert!(
        detalle.contains(&format!("PR #{PR}")),
        "the page names the PR: {detalle}"
    );
    assert!(
        detalle.contains("PrAbierta"),
        "the page names the state: {detalle}"
    );
}

/// M-5613 (MOTOR-PASADA-BARATA style): an old attempt already returned
/// (`Devuelto`) is not a live sibling — when the new PR stands unsigned
/// with no encargo, the PO is still paged. Dead attempts never silence
/// a real PO wait.
#[test]
fn intento_viejo_devuelto_no_calla_al_po() {
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path();
    let mut db = base(inbox);
    camina_a_pr_abierta(&mut db, inbox, REWORK, HEAD, "v");
    relay_log::registrar(
        &mut db,
        &Evento::Devuelto {
            pedido: pedido_id(REWORK),
            motivo: "po returned it".to_string(),
            actor: actor(),
            en: en(),
            cause: None,
        },
        "devuelto-test",
        None,
    )
    .unwrap();
    let viejo = relay_log::proyeccion::leer(&db, &pedido_id(REWORK))
        .unwrap()
        .expect("projection exists");
    assert_eq!(viejo.estado().fase(), Fase::Devuelto);
    camina_a_pr_abierta(&mut db, inbox, PEDIDO, HEAD, "r");
    let detalle = espera(&db).expect("a dead attempt never silences a PO wait");
    assert!(
        detalle.contains(&format!("PR #{PR}")),
        "the page names the PR: {detalle}"
    );
}

/// Drives one pedido from `PrAbierta` through signature and the merge
/// queue into a red merge verdict: the order stands `Devuelto` on `head`.
fn rojo_de_merge(base: &mut rusqlite::Connection, pedido: &str, head: &str) {
    let id = pedido_id(pedido);
    relay_log::registrar(
        base,
        &Evento::Firmada {
            pedido: id.clone(),
            head: sha(head),
            actor: actor(),
            en: en(),
            harness: None,
            sesion: None,
            nota: None,
        },
        "firma-test",
        None,
    )
    .unwrap();
    relay_log::registrar(
        base,
        &Evento::EncoladaMerge {
            pedido: id.clone(),
            actor: actor(),
            en: en(),
        },
        "encola-test",
        None,
    )
    .unwrap();
    relay_log::registrar(
        base,
        &Evento::GateTerminado {
            pedido: id.clone(),
            head: sha(head),
            verde: false,
            actor: actor(),
            en: en(),
        },
        "rojo-merge-test",
        None,
    )
    .unwrap();
    let proyectado = relay_log::proyeccion::leer(base, &id)
        .unwrap()
        .expect("projection exists");
    assert_eq!(proyectado.estado().fase(), Fase::Devuelto);
}

/// Re-registers the PR on `head` after the return (the PM moves the branch
/// onto main and registers the same PR again, same or new head).
fn reabre_pr(base: &mut rusqlite::Connection, pedido: &str, head: &str) {
    let id = pedido_id(pedido);
    relay_log::registrar(
        base,
        &Evento::PrAbierta {
            pedido: id.clone(),
            pr: relay_core::ids::NumeroPr::nuevo(PR).unwrap(),
            head: sha(head),
            actor: actor(),
            en: en(),
        },
        "reabre-test",
        None,
    )
    .unwrap();
    let proyectado = relay_log::proyeccion::leer(base, &id)
        .unwrap()
        .expect("projection exists");
    assert_eq!(proyectado.estado().fase(), Fase::PrAbierta);
}

/// ESPERA-PO-TRAS-ROJO (#1817 shape): merge gate red on a head, PR back to
/// `PrAbierta` on the same head. The turn is the PM's rework — the PO is
/// never paged.
#[test]
fn merge_rojo_mismo_head_es_del_pm_no_del_po() {
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path();
    let mut db = base(inbox);
    camina_a_pr_abierta(&mut db, inbox, PEDIDO, HEAD, "r");
    rojo_de_merge(&mut db, PEDIDO, HEAD);
    reabre_pr(&mut db, PEDIDO, HEAD);
    assert_eq!(
        espera(&db),
        None,
        "a same-head return from a red merge gate never pages the PO"
    );
}

/// A newer-head `PrAbierta` after the red verdict is new work awaiting
/// signature: the PO is still paged.
#[test]
fn merge_rojo_con_head_nuevo_sigue_al_po() {
    const NUEVO: &str = "cccccccccccccccccccccccccccccccccccccccc";
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path();
    let mut db = base(inbox);
    camina_a_pr_abierta(&mut db, inbox, PEDIDO, HEAD, "r");
    rojo_de_merge(&mut db, PEDIDO, HEAD);
    reabre_pr(&mut db, PEDIDO, NUEVO);
    let detalle = espera(&db).expect("a newer head still waits on the PO");
    assert!(
        detalle.contains(&format!("PR #{PR}")),
        "the page names the PR: {detalle}"
    );
}
