#![allow(clippy::expect_used)]
//! SESION-DETENER-AL-CERRAR: closing, dropping or discarding an attempt
//! asks to stop that attempt's session, as an effect (never a sweep).

use relay_core::Efecto;

#[macro_use]
#[path = "helpers/pasos.rs"]
mod pasos;

use pasos::*;

fn detiene(t: &relay_core::Transicion) -> usize {
    t.efectos()
        .iter()
        .filter(|e| **e == Efecto::Detener { sesion: ses() })
        .count()
}

#[test]
fn cerrado_pide_detener_la_sesion_del_intento() {
    let t = corre_t(&ped(), &flujo_cierre());
    assert_eq!(detiene(&t[8]), 1);
}

#[test]
fn caido_pide_detener_la_sesion_del_intento() {
    let t = corre_t(&ped(), &[hasta_trabajando(), vec![S::Caer("I-1")]].concat());
    assert_eq!(detiene(&t[2]), 1);
}

#[test]
fn descartado_pide_detener_la_sesion_del_intento() {
    let t = corre_t(&ped(), &[flujo_base(), vec![S::Descartar]].concat());
    assert_eq!(detiene(&t[6]), 1);
}
