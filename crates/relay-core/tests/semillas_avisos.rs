#![allow(clippy::expect_used)]
//! 13 semillas de la familia B (avisos) de `MAQUINA-ESTADOS.md` §1:
//! cada una lleva el ticket que reproduce.

use relay_core::avisos_tabla::clave_aviso;
use relay_core::{Efecto, Fase, Rechazo};

#[macro_use]
#[path = "helpers/pasos.rs"]
mod pasos;

use pasos::*;

// AVISO-ESTADO-ACTUAL: EnRevision is a result read with `relay estado`,
// never a notice (AVISOS-RESULTADO-A-EVENTO).
#[test]
fn aviso_estado_actual() {
    let t = corre_t(&ped(), &hasta_revision());
    assert!(avisos(&t[3]).is_empty(), "{:?}", t[3].efectos());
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

// AVISO-ESCALADO-UNA-VEZ: re-enqueueing for merge notifies nobody: the
// queue is read, not announced (AVISOS-RESULTADO-A-EVENTO).
#[test]
fn aviso_escalado_una_vez() {
    let p = corre(&ped(), &[flujo_base(), vec![S::Encolar]].concat());
    let t = corre_t(&p, &[S::Encolar]);
    assert!(avisos(&t[0]).is_empty(), "{:?}", t[0].efectos());
}

// AVISO-SE-REPITE: a new head is not a notice to the PO; its signature
// request comes from the registration (AVISOS-RESULTADO-A-EVENTO).
#[test]
fn aviso_se_repite() {
    let p = corre(&ped(), &flujo_base()[..5]);
    let t = corre_t(&p, &[S::AbrirB(7)]);
    assert!(avisos(&t[0]).is_empty(), "{:?}", t[0].efectos());
}

// MOTOR-AVISO-ACTUAL: a return is not a table notice; the act that returns
// tells the dev (AVISOS-RESULTADO-A-EVENTO).
#[test]
fn motor_aviso_actual() {
    let t = corre_t(&ped(), &[hasta_entregado(), vec![S::Devolver]].concat());
    assert!(avisos(&t[3]).is_empty(), "{:?}", t[3].efectos());
}

// RUTEO-DEDUP-TECNICO: cada transicion tiene su propia clave.
#[test]
fn ruteo_dedup_tecnico() {
    let id = ped().id().as_str().to_string();
    assert_ne!(
        clave_aviso(&id, Fase::Entregado, Fase::EnRevision, "po"),
        clave_aviso(&id, Fase::EnRevision, Fase::PrAbierta, "po")
    );
}

// FOCO-COHERENTE-FALSO: entregar no avisa (el gate aun no hablo).
#[test]
fn foco_coherente_falso() {
    let t = corre_t(&ped(), &hasta_entregado());
    assert!(avisos(&t[2]).is_empty());
}

// CHECKOUT-TRABAJADO-AVISA: encolar no spamea avisos.
#[test]
fn checkout_trabajado_avisa() {
    let t = corre_t(&ped(), &[flujo_base(), vec![S::Encolar]].concat());
    assert!(avisos(&t[6]).is_empty());
}

// VIGIA-MECANICO: detener pide detener la sesion viva.
#[test]
fn vigia_mecanico() {
    let t = corre_t(&ped(), &[hasta_trabajando(), vec![S::Detener]].concat());
    assert!(t[2].efectos().contains(&Efecto::Detener { sesion: ses() }));
}

// DECISION-ASISTENTE-CIERRA: cerrar no avisa a nadie.
#[test]
fn decision_asistente_cierra() {
    let t = corre_t(&ped(), &flujo_cierre());
    assert!(avisos(&t[8]).is_empty());
}

// GATE-ENTREGA-OK-DESPIERTA: revisar pide corrida del gate.
#[test]
fn gate_entrega_ok_despierta() {
    let t = corre_t(&ped(), &hasta_revision());
    assert!(t[3]
        .efectos()
        .contains(&Efecto::PedirGate { arbol: arbol() }));
}

// ACK-FANTASMA-CLAUDE: descartar no fabrica avisos.
#[test]
fn ack_fantasma_claude() {
    let t = corre_t(&ped(), &[flujo_base(), vec![S::Descartar]].concat());
    assert!(avisos(&t[6]).is_empty());
}
