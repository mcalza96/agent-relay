#![allow(clippy::expect_used)]
//! DEVOLUCION-ANULADA: a wrong return is undone while its rework waits in
//! the queue. The unstarted attempt is dropped (stopped, never a failure)
//! and the order goes back to its PR on the head the return refused; once
//! the rework has a session, the table refuses the undo.

use crate::pasos::{actor, corre, en, flujo_base, iid, ped, S};
use relay_core::{aplicar, Estado, Evento, NumeroPr, Pedido, Rechazo, Sha};

fn head() -> Sha {
    Sha::nuevo("a".repeat(40)).expect("fijo")
}

fn anula(p: &Pedido, intento: &str) -> Evento {
    Evento::DevolucionAnulada {
        pedido: p.id().clone(),
        intento: iid(intento),
        head: head(),
        motivo: "hallazgo falso".into(),
        actor: actor(),
        en: en(),
    }
}

/// Returned after its PR opened, rework queued as I-2, not started.
fn devuelto_en_cola() -> Pedido {
    corre(
        &ped(),
        &[flujo_base(), vec![S::Devolver, S::Reintentar("I-2")]].concat(),
    )
}

#[test]
fn a_queued_rework_is_undone_back_to_its_pr() {
    let p = devuelto_en_cola();
    let t = aplicar(&p, &anula(&p, "I-2")).expect("valida");
    let nuevo = t.nuevo_pedido();
    assert_eq!(
        nuevo.estado(),
        &Estado::PrAbierta {
            pr: Some(NumeroPr::nuevo(7).expect("fijo")),
            head: Some(head()),
        }
    );
    let ultimo = nuevo.intentos().last().expect("intento");
    assert_eq!(ultimo.id(), &iid("I-2"));
    assert!(ultimo.fin().is_some(), "the dropped attempt is liquidated");
}

#[test]
fn a_started_rework_cannot_be_undone() {
    let p = corre(&devuelto_en_cola(), &[S::Arrancar("I-2")]);
    assert!(matches!(
        aplicar(&p, &anula(&p, "I-2")),
        Err(Rechazo::TransicionInvalida { .. })
    ));
}

#[test]
fn only_the_last_attempt_is_undone() {
    let p = devuelto_en_cola();
    assert!(matches!(
        aplicar(&p, &anula(&p, "I-1")),
        Err(Rechazo::IntentoDesconocido)
    ));
}

#[test]
fn a_rework_without_a_pr_has_nothing_to_go_back_to() {
    let p = corre(
        &ped(),
        &[
            S::Lanzar("I-1"),
            S::Arrancar("I-1"),
            S::Entregar("I-1"),
            S::Devolver,
            S::Reintentar("I-2"),
        ],
    );
    assert!(matches!(
        aplicar(&p, &anula(&p, "I-2")),
        Err(Rechazo::PrSinRegistrar)
    ));
}
