#![allow(clippy::expect_used)]
//! REVISOR-MUERE-CON-PEDIDO: a terminal request (merged, closed or
//! discarded) stops its reviewers through the engine's effects, and a
//! review event on a terminal request is rejected instead of accepted in
//! any state.
//!
//! The effect is read through its JSON so this test compiles against a
//! tree without the variant and fails on the expected value, not on a
//! missing name.

use relay_core::{aplicar, Evento, Pedido, Rechazo, Transicion};

#[macro_use]
#[path = "helpers/pasos.rs"]
mod pasos;

use pasos::*;

fn detiene_revisores(t: &Transicion) -> usize {
    let efectos = serde_json::to_value(t.efectos()).expect("efectos a json");
    efectos
        .as_array()
        .map(|lista| {
            lista
                .iter()
                .filter(|e| e.as_str() == Some("StopReviewers"))
                .count()
        })
        .unwrap_or(0)
}

#[test]
fn mergeada_y_cerrado_detienen_a_los_revisores() {
    let t = corre_t(&ped(), &flujo_cierre());
    assert_eq!(
        detiene_revisores(&t[7]),
        1,
        "Mergeada: {:?}",
        t[7].efectos()
    );
    assert_eq!(detiene_revisores(&t[8]), 1, "Cerrado: {:?}", t[8].efectos());
}

#[test]
fn descartado_detiene_a_los_revisores() {
    let t = corre_t(&ped(), &[flujo_base(), vec![S::Descartar]].concat());
    assert_eq!(detiene_revisores(&t[6]), 1, "efectos: {:?}", t[6].efectos());
}

#[test]
fn una_pr_abierta_no_detiene_a_los_revisores() {
    let t = corre_t(&ped(), &flujo_base());
    assert!(t.iter().all(|x| detiene_revisores(x) == 0));
}

fn revision_caida(p: &Pedido) -> Evento {
    paso!(p, RevisionCaida, head: head_a(), lente: "inverso".into(), motivo: "tiempo".into())
}

fn revisado(p: &Pedido) -> Evento {
    paso!(
        p,
        Revisado,
        head: head_a(),
        lente: "inverso".into(),
        veredicto: "ok".into(),
        n_hallazgos: 0,
        confidence: None,
        n_blocking: 0
    )
}

fn ronda(p: &Pedido) -> Evento {
    paso!(
        p,
        RoundDecided,
        head: head_a(),
        decision: "approve".into(),
        decides: false,
        efecto: "sombra".into()
    )
}

fn revision_pm(p: &Pedido) -> Evento {
    paso!(p, RevisionPm, head: head_a())
}

fn eventos_de_revision(p: &Pedido) -> Vec<Evento> {
    vec![revision_caida(p), revisado(p), ronda(p), revision_pm(p)]
}

#[test]
fn un_evento_de_revision_sobre_un_pedido_terminal_se_rechaza() {
    let cerrado = corre(&ped(), &flujo_cierre());
    let mergeado = corre(
        &ped(),
        &[flujo_base(), vec![S::Encolar, S::Mergar]].concat(),
    );
    let descartado = corre(&ped(), &[flujo_base(), vec![S::Descartar]].concat());
    for p in [cerrado, mergeado, descartado] {
        for e in eventos_de_revision(&p) {
            let r = aplicar(&p, &e).expect_err("terminal: rechaza");
            assert!(
                matches!(r, Rechazo::TransicionInvalida { .. }),
                "{} en {}: {r:?}",
                e.nombre(),
                p.estado().nombre()
            );
        }
    }
}

#[test]
fn un_evento_de_revision_sobre_una_pr_viva_es_un_hecho_sin_efectos() {
    let abierta = corre(&ped(), &flujo_base());
    let devuelto = corre(&ped(), &[flujo_base(), vec![S::Devolver]].concat());
    for p in [abierta, devuelto] {
        for e in eventos_de_revision(&p) {
            let t = aplicar(&p, &e).expect("PR viva: acepta");
            assert_eq!(t.nuevo_pedido(), &p, "{}", e.nombre());
            assert!(t.efectos().is_empty(), "{}", e.nombre());
        }
    }
}
