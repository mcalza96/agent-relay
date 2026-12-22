#![allow(clippy::expect_used)]
//! 11 semillas de la familia B (avisos) de `MAQUINA-ESTADOS.md` §1:
//! cada una lleva el ticket que reproduce.

use relay_core::{Efecto, Fase, Rechazo};

use crate::pasos;

use pasos::*;

fn fase(t: &relay_core::Transicion) -> Fase {
    t.nuevo_pedido().estado().fase()
}

// AVISO-ESTADO-ACTUAL: the review request reaches EnRevision, a result read
// with `relay estado`.
#[test]
fn aviso_estado_actual() {
    let t = corre_t(&ped(), &hasta_revision());
    assert_eq!(fase(&t[3]), Fase::EnRevision);
}

// AVISO-MOTOR-UNA-VEZ: repetir revision no re-avisa (se rechaza).
#[test]
fn aviso_motor_una_vez() {
    let p = corre(&ped(), &hasta_revision());
    assert!(matches!(
        falla(&p, &S::Revisar),
        Rechazo::TransicionInvalida { .. }
    ));
}

// AVISO-ESCALADO-UNA-VEZ: re-enqueueing for merge stays in the queue.
#[test]
fn aviso_escalado_una_vez() {
    let p = corre(&ped(), &[flujo_base(), vec![S::Encolar]].concat());
    let t = corre_t(&p, &[S::Encolar]);
    assert_eq!(fase(&t[0]), Fase::EnColaMerge);
}

// AVISO-SE-REPITE: a new head keeps the request at its open PR.
#[test]
fn aviso_se_repite() {
    let p = corre(&ped(), &flujo_base()[..5]);
    let t = corre_t(&p, &[S::AbrirB(7)]);
    assert_eq!(fase(&t[0]), Fase::PrAbierta);
}

// MOTOR-AVISO-ACTUAL: returning a delivery reaches Devuelto.
#[test]
fn motor_aviso_actual() {
    let t = corre_t(&ped(), &[hasta_entregado(), vec![S::Devolver]].concat());
    assert_eq!(fase(&t[3]), Fase::Devuelto);
}

// FOCO-COHERENTE-FALSO: delivering reaches Entregado.
#[test]
fn foco_coherente_falso() {
    let t = corre_t(&ped(), &hasta_entregado());
    assert_eq!(fase(&t[2]), Fase::Entregado);
}

// CHECKOUT-TRABAJADO-AVISA: enqueueing reaches EnColaMerge.
#[test]
fn checkout_trabajado_avisa() {
    let t = corre_t(&ped(), &[flujo_base(), vec![S::Encolar]].concat());
    assert_eq!(fase(&t[6]), Fase::EnColaMerge);
}

// VIGIA-MECANICO: detener pide detener la sesion viva.
#[test]
fn vigia_mecanico() {
    let t = corre_t(&ped(), &[hasta_trabajando(), vec![S::Detener]].concat());
    assert!(t[2].efectos().contains(&Efecto::Detener { sesion: ses() }));
}

// DECISION-ASISTENTE-CIERRA: closing reaches Cerrado.
#[test]
fn decision_asistente_cierra() {
    let t = corre_t(&ped(), &flujo_cierre());
    assert_eq!(fase(&t[8]), Fase::Cerrado);
}

// ACK-FANTASMA-CLAUDE: discarding reaches Descartado.
#[test]
fn ack_fantasma_claude() {
    let t = corre_t(&ped(), &[flujo_base(), vec![S::Descartar]].concat());
    assert_eq!(fase(&t[6]), Fase::Descartado);
}
