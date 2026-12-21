//! CIERRE-PR-MERGEADA: `registrar_mergeada_si_falta` on an order already
//! standing in the merge queue records only `Mergeada`. Rebuilding the
//! signature over it is refused by the transition table (`Firmada` is
//! invalid in `EnColaMerge`), so the close of a forge-merged PR whose head
//! moved without updating the receipt used to fail instead of closing.
//! Earlier orders still owe the queue step, and when
//! the forge merged a head the machine never saw (#1672: the PR moved past
//! its last `PrAbierta`), the walk first records that head. The walk never
//! fabricates a `Firmada`: the forge merge is not a PO act.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::estado::{Estado, Pedido};
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{ArbolId, IntentoId, NumeroPr, PedidoId, SesionId, Sha, Ticket};
use std::path::Path;

const AHORA: &str = "2026-12-15T00:00:00Z";
const ACTOR: &str = "cerrar";
const STALE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn sha(valor: &str) -> Sha {
    Sha::nuevo(valor.to_string()).expect("sha de prueba")
}

fn actor() -> Actor {
    Actor::nuevo(ACTOR).expect("actor de prueba")
}

fn en() -> Instante {
    Instante::nuevo(AHORA).expect("instante de prueba")
}

fn sembrar(base: &mut rusqlite::Connection, pedido: &str) {
    let id = PedidoId::nuevo(pedido.to_string()).expect("pedido de prueba");
    let ticket = Ticket::nuevo(pedido.to_string()).expect("ticket de prueba");
    let semilla = Pedido::nuevo(id, ticket, format!("dev/{pedido}"));
    let tx = base
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .expect("tx de siembra");
    relay_log::sembrar(&tx, &semilla, AHORA).expect("siembra");
    tx.commit().expect("commit de siembra");
}

/// Drives `pedido` to `EnColaMerge` over the stale head through typed
/// events, like the motor queue did before the forge merged the rework.
fn encolar(base: &mut rusqlite::Connection, pedido: &str) {
    llevar(base, pedido, usize::MAX);
}

/// The first `pasos` events of the queue walk (`5` stops at `PrAbierta`).
fn llevar(base: &mut rusqlite::Connection, pedido: &str, pasos: usize) {
    let id = PedidoId::nuevo(pedido.to_string()).expect("pedido de prueba");
    let intento = IntentoId::nuevo("I-1".to_string()).expect("intento de prueba");
    let sesion = SesionId::nuevo("ses_1".to_string()).expect("sesion de prueba");
    let rama = format!("dev/{pedido}");
    let eventos = vec![
        Evento::Lanzado {
            pedido: id.clone(),
            intento: intento.clone(),
            base: sha(STALE),
            rama,
            actor: actor(),
            en: en(),
        },
        Evento::Arrancado {
            pedido: id.clone(),
            intento: intento.clone(),
            sesion,
            actor: actor(),
            en: en(),
        },
        Evento::Entregado {
            pedido: id.clone(),
            intento: intento.clone(),
            head: sha(STALE),
            actor: actor(),
            en: en(),
        },
        Evento::ARevision {
            pedido: id.clone(),
            arbol: ArbolId::nuevo(STALE.to_string()).expect("arbol de prueba"),
            actor: actor(),
            en: en(),
        },
        Evento::PrAbierta {
            pedido: id.clone(),
            pr: NumeroPr::nuevo(7).expect("pr de prueba"),
            head: sha(STALE),
            actor: actor(),
            en: en(),
        },
        Evento::Firmada {
            pedido: id.clone(),
            head: sha(STALE),
            actor: actor(),
            en: en(),
            harness: None,
            sesion: None,
            nota: None,
        },
        Evento::EncoladaMerge {
            pedido: id.clone(),
            actor: actor(),
            en: en(),
        },
    ];
    for (n, evento) in eventos.into_iter().take(pasos).enumerate() {
        relay_log::registrar(base, &evento, &format!("t/{pedido}#{n}"), None).expect("registra");
    }
}

fn estado_de(root: &Path, pedido: &str) -> Estado {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).expect("eventos.db");
    let id = PedidoId::nuevo(pedido.to_string()).expect("pedido de prueba");
    relay_log::proyeccion::leer(&base, &id)
        .expect("lee")
        .expect("hay proyeccion")
        .estado()
        .clone()
}

#[test]
fn mergeada_si_falta_sobre_encolado_no_reconstruye_la_firma() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).expect(".lanzar");
    let ruta = relay_log::ruta_db(&root);
    let mut base = relay_log::conectar(&ruta).expect("eventos.db");
    sembrar(&mut base, "T-1");
    drop(base);
    let mut base = relay_log::conectar(&ruta).expect("eventos.db");
    encolar(&mut base, "T-1");
    drop(base);
    assert_eq!(estado_de(&root, "T-1"), Estado::EnColaMerge);

    let n = relay_engine_entrega::cohorte_eventos::registrar_mergeada_si_falta(
        &root,
        &["T-1".to_string()],
        HEAD,
        ACTOR,
        AHORA,
    )
    .expect("solo Mergeada");
    assert_eq!(n, 1);
    assert_eq!(estado_de(&root, "T-1"), Estado::Mergeado);
    let base = relay_log::conectar(&ruta).expect("eventos.db");
    assert!(
        !relay_log::aprobada_cubre(&base, "T-1", HEAD).expect("cubre"),
        "no rebuilt signature over the queued order"
    );
    assert!(
        relay_log::mergeada_registrada(&base, "T-1").expect("registrada"),
        "Mergeada lands"
    );
}

/// CIERRE-UNICO: a `Devuelto` order whose head reached main anyway (a hand
/// merge of a returned head) takes `Mergeada` straight — rebuilding an
/// `Approved` over it is refused by the table, so only `Mergeada` is owed.
#[test]
fn mergeada_si_falta_sobre_devuelto_no_reconstruye_la_firma() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).expect(".lanzar");
    let ruta = relay_log::ruta_db(&root);
    let mut base = relay_log::conectar(&ruta).expect("eventos.db");
    sembrar(&mut base, "T-5");
    encolar(&mut base, "T-5");
    let devuelto = Evento::Devuelto {
        pedido: PedidoId::nuevo("T-5".to_string()).expect("pedido de prueba"),
        motivo: "revisar devuelve".to_string(),
        actor: actor(),
        en: en(),
        cause: Some(relay_core::evento::ReturnCause::Review),
    };
    relay_log::registrar(&mut base, &devuelto, "t/T-5#devuelto", None).expect("registra");
    drop(base);
    assert_eq!(estado_de(&root, "T-5"), Estado::Devuelto);

    let n = relay_engine_entrega::cohorte_eventos::registrar_mergeada_si_falta(
        &root,
        &["T-5".to_string()],
        STALE,
        ACTOR,
        AHORA,
    )
    .expect("solo Mergeada sobre el devuelto");
    assert_eq!(n, 1);
    assert_eq!(estado_de(&root, "T-5"), Estado::Mergeado);
    let base = relay_log::conectar(&ruta).expect("eventos.db");
    assert!(
        !relay_log::aprobada_cubre(&base, "T-5", HEAD).expect("cubre"),
        "no rebuilt signature over the returned order"
    );
    assert!(
        relay_log::mergeada_registrada(&base, "T-5").expect("registrada"),
        "Mergeada lands"
    );
}

/// #1672: the PR stood on `STALE` in the machine, then moved to `HEAD`
/// without a new `PrAbierta`, and the forge merged `HEAD`. The rebuilt
/// signature over `HEAD` used to be refused (I3) on every reconcile pass;
/// the walk now records the merged head first and closes the order.
#[test]
fn mergeada_si_falta_con_head_no_visto_registra_el_head_y_mergea() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).expect(".lanzar");
    let ruta = relay_log::ruta_db(&root);
    let mut base = relay_log::conectar(&ruta).expect("eventos.db");
    sembrar(&mut base, "T-2");
    llevar(&mut base, "T-2", 5);
    drop(base);
    assert!(matches!(
        estado_de(&root, "T-2"),
        Estado::PrAbierta { head: Some(h), .. } if h == sha(STALE)
    ));

    relay_engine_entrega::cohorte_eventos::registrar_mergeada_si_falta(
        &root,
        &["T-2".to_string()],
        HEAD,
        ACTOR,
        AHORA,
    )
    .expect("the merged head is recorded before its queue step");
    assert_eq!(estado_de(&root, "T-2"), Estado::Mergeado);
    let base = relay_log::conectar(&ruta).expect("eventos.db");
    assert!(
        relay_log::aprobada_cubre(&base, "T-2", HEAD).expect("cubre"),
        "the rebuilt signature binds to the merged head"
    );
    let encoladas: i64 = base
        .query_row(
            "SELECT COUNT(*) FROM eventos WHERE pedido = 'T-2' AND tipo = 'EncoladaMerge'",
            [],
            |f| f.get(0),
        )
        .expect("cuenta");
    assert_eq!(encoladas, 1, "the queue step of the merged head lands");
}

/// #1930: a gate on the old head was still running when the PR moved to a
/// new head. Its red verdict must not walk the order; the green verdict on
/// the new head then lands.
#[test]
fn un_veredicto_de_un_head_viejo_no_mueve_el_pedido() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).expect(".lanzar");
    let ruta = relay_log::ruta_db(&root);
    let mut base = relay_log::conectar(&ruta).expect("eventos.db");
    sembrar(&mut base, "T-3");
    encolar(&mut base, "T-3");
    let id = PedidoId::nuevo("T-3".to_string()).expect("pedido");
    let nuevos = vec![
        Evento::PrAbierta {
            pedido: id.clone(),
            pr: NumeroPr::nuevo(7).expect("pr"),
            head: sha(HEAD),
            actor: actor(),
            en: en(),
        },
        Evento::Firmada {
            pedido: id.clone(),
            head: sha(HEAD),
            actor: actor(),
            en: en(),
            harness: None,
            sesion: None,
            nota: None,
        },
        Evento::EncoladaMerge {
            pedido: id,
            actor: actor(),
            en: en(),
        },
    ];
    for (n, evento) in nuevos.into_iter().enumerate() {
        relay_log::registrar(&mut base, &evento, &format!("t/T-3/nuevo#{n}"), None)
            .expect("registra");
    }
    drop(base);
    assert_eq!(estado_de(&root, "T-3"), Estado::EnColaMerge);

    let pedidos = ["T-3".to_string()];
    let viejo = relay_engine_entrega::cohorte_eventos::registrar_veredicto(
        &root,
        &pedidos,
        &sha(STALE),
        false,
        AHORA,
    )
    .expect("veredicto viejo");
    assert_eq!(viejo, 0, "the old head's verdict is skipped");
    assert_eq!(estado_de(&root, "T-3"), Estado::EnColaMerge);

    let nuevo = relay_engine_entrega::cohorte_eventos::registrar_veredicto(
        &root,
        &pedidos,
        &sha(HEAD),
        true,
        AHORA,
    )
    .expect("veredicto nuevo");
    assert_eq!(nuevo, 1, "the current head's verdict lands");
}

/// #2018: a red merge gate sent the signed order back to `PrAbierta` on the
/// same head; its old `Firmada` stays in the log. The owner then merged the
/// PR by hand: closing it records the queue step over that head again (the
/// queue is an act of its own), never a second signature.
#[test]
fn mergeada_si_falta_tras_rojo_de_merge_encola_el_mismo_head() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).expect(".lanzar");
    let ruta = relay_log::ruta_db(&root);
    let mut base = relay_log::conectar(&ruta).expect("eventos.db");
    sembrar(&mut base, "T-4");
    encolar(&mut base, "T-4");
    let rojo = Evento::GateTerminado {
        pedido: PedidoId::nuevo("T-4".to_string()).expect("pedido de prueba"),
        head: sha(STALE),
        verde: false,
        actor: actor(),
        en: en(),
    };
    relay_log::registrar(&mut base, &rojo, "t/T-4#rojo", None).expect("registra");
    // The PR is registered again over the same head after the red (as #2018).
    let reabierta = Evento::PrAbierta {
        pedido: PedidoId::nuevo("T-4".to_string()).expect("pedido de prueba"),
        pr: NumeroPr::nuevo(7).expect("pr de prueba"),
        head: sha(STALE),
        actor: actor(),
        en: en(),
    };
    relay_log::registrar(&mut base, &reabierta, "t/T-4#pr", None).expect("registra");
    drop(base);
    assert!(matches!(estado_de(&root, "T-4"), Estado::PrAbierta { .. }));

    relay_engine_entrega::cohorte_eventos::registrar_mergeada_si_falta(
        &root,
        &["T-4".to_string()],
        STALE,
        ACTOR,
        AHORA,
    )
    .expect("the returned order is queued again and merged");
    assert_eq!(estado_de(&root, "T-4"), Estado::Mergeado);
}

/// AWAY-ENCOLA-ESTADO: `relay away merge` queued a row over an order still
/// `PrAbierta`, and the drainer retired it as stale (G-4517, 2026-12-21).
/// The owner's window now records its approval of the open head, so the
/// queue step the row needs is accepted; another head records nothing.
#[test]
fn la_ventana_away_aprueba_el_head_abierto_y_deja_encolar() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).expect(".lanzar");
    let mut base = relay_log::conectar(&relay_log::ruta_db(&root)).expect("eventos.db");
    sembrar(&mut base, "T-5");
    llevar(&mut base, "T-5", 5);
    let id = PedidoId::nuevo("T-5".to_string()).expect("pedido de prueba");
    let doc = serde_json::json!({"id": "T-5", "pr": 7, "status": "delivered", "commit": STALE});
    relay_log::registrar_recibo(&mut base, &root, &id, &doc, AHORA, "test", "t/T-5#recibo")
        .expect("recibo");
    drop(base);
    let otro =
        relay_engine_entrega::cohorte_eventos::aprobar_por_ventana(&root, 7, HEAD, "claude", AHORA)
            .expect("another head");
    assert_eq!(otro, 0, "an approval names the head it covers");
    assert!(
        !relay_engine_entrega::cohorte_eventos::rechazan_encolada(&root, 7, "claude", AHORA)
            .expect("lee")
            .is_empty(),
        "an open PR does not enter the queue"
    );
    let n = relay_engine_entrega::cohorte_eventos::aprobar_por_ventana(
        &root, 7, STALE, "claude", AHORA,
    )
    .expect("approves");
    assert_eq!(n, 1);
    assert!(
        relay_engine_entrega::cohorte_eventos::rechazan_encolada(&root, 7, "claude", AHORA)
            .expect("lee")
            .is_empty(),
        "the approved order enters the queue"
    );
}
