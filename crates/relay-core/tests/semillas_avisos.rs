#![allow(clippy::expect_used)]
//! 13 semillas de la familia B (avisos) de `MAQUINA-ESTADOS.md` §1:
//! cada una lleva el ticket que reproduce.

use relay_core::{Efecto, Rechazo};

#[macro_use]
#[path = "helpers/pasos.rs"]
mod pasos;

use pasos::*;
// AVISO-ESTADO-ACTUAL: EnRevision avisa al PM, una sola vez.
#[test]
fn aviso_estado_actual() {
    let t = corre_t(&ped(), &hasta_revision());
    assert_eq!(avisos(&t[3]).len(), 1);
    assert!(avisos(&t[3])[0].avisa_a("pm"));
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

// AVISO-ESCALADO-UNA-VEZ: la espera de main escala al duenyo una vez.
#[test]
fn aviso_escalado_una_vez() {
    let p = corre(&ped(), &[flujo_base(), vec![S::Encolar]].concat());
    let t = corre_t(&p, &[S::Encolar]);
    assert_eq!(avisos(&t[0]).len(), 1);
    assert!(avisos(&t[0])[0].avisa_a("pm-urgencias"));
}

// AVISO-SE-REPITE: head nuevo re-avisa al PO sin duplicar.
#[test]
fn aviso_se_repite() {
    let p = corre(&ped(), &flujo_base()[..5]);
    let t = corre_t(&p, &[S::AbrirB(7)]);
    assert_eq!(avisos(&t[0]).len(), 1);
    assert!(avisos(&t[0])[0].avisa_a("po"));
}

// MOTOR-AVISO-ACTUAL: devolver avisa al PM del pedido.
#[test]
fn motor_aviso_actual() {
    let t = corre_t(&ped(), &[hasta_entregado(), vec![S::Devolver]].concat());
    assert_eq!(avisos(&t[3]).len(), 1);
    assert!(avisos(&t[3])[0].avisa_a("pm"));
}

// RUTEO-DEDUP-TECNICO: cada transicion tiene su propia clave.
#[test]
fn ruteo_dedup_tecnico() {
    let t = corre_t(&ped(), &[hasta_revision(), vec![S::Abrir(7)]].concat());
    assert_ne!(avisos(&t[3])[0], avisos(&t[4])[0]);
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

// OBLIGACION-ABIERTA: revisar abre obligacion al PM con plazo.
#[test]
fn obligacion_abierta() {
    let t = corre_t(&ped(), &hasta_revision());
    assert!(t[3]
        .efectos()
        .contains(&Efecto::obligacion("pm", "revision_min")));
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
