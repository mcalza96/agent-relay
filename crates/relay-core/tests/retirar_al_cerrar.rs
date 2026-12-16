#![allow(clippy::expect_used)]
//! WORKTREE-AL-CERRAR: closing, dropping or discarding a request asks to
//! retire its worktree, as an effect (never a sweep), next to the stop.
//!
//! The effect is read through its JSON so this test compiles against a
//! tree without the variant and fails on the expected value, not on a
//! missing name.

use relay_core::Transicion;

#[macro_use]
#[path = "helpers/pasos.rs"]
mod pasos;

use pasos::*;

fn retira(t: &Transicion) -> usize {
    let efectos = serde_json::to_value(t.efectos()).expect("efectos a json");
    efectos
        .as_array()
        .map(|lista| {
            lista
                .iter()
                .filter(|e| {
                    e.get("RetirarWorktree")
                        .and_then(|v| v.get("pedido"))
                        .and_then(|v| v.as_str())
                        == Some("P-SEM")
                })
                .count()
        })
        .unwrap_or(0)
}

#[test]
fn cerrado_pide_retirar_el_worktree() {
    let t = corre_t(&ped(), &flujo_cierre());
    assert_eq!(retira(&t[8]), 1, "efectos: {:?}", t[8].efectos());
}

#[test]
fn caido_pide_retirar_el_worktree() {
    let t = corre_t(&ped(), &[hasta_trabajando(), vec![S::Caer("I-1")]].concat());
    assert_eq!(retira(&t[2]), 1, "efectos: {:?}", t[2].efectos());
}

#[test]
fn descartado_pide_retirar_el_worktree() {
    let t = corre_t(&ped(), &[flujo_base(), vec![S::Descartar]].concat());
    assert_eq!(retira(&t[6]), 1, "efectos: {:?}", t[6].efectos());
}
