#![allow(clippy::expect_used)]
//! WORKTREE-AL-CERRAR: closing, dropping or discarding a request asks to
//! retire its worktree, as an effect (never a sweep), next to the stop.
//!
//! The effect is read through its JSON so this test compiles against a
//! tree without the variant and fails on the expected value, not on a
//! missing name.

use relay_core::Transicion;

use crate::pasos;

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

fn cierra_pr(t: &Transicion) -> usize {
    let efectos = serde_json::to_value(t.efectos()).expect("efectos a json");
    efectos
        .as_array()
        .map(|lista| {
            lista
                .iter()
                .filter(|e| e.as_str() == Some("CerrarPr") || e.get("CerrarPr").is_some())
                .count()
        })
        .unwrap_or(0)
}

/// CAUSAS-Y-DESCARTE: the PR of a terminal request closes as an effect of the
/// same transition, so a discard never leaves it open.
#[test]
fn cerrado_y_descartado_cierran_la_pr() {
    let t = corre_t(&ped(), &flujo_cierre());
    assert_eq!(cierra_pr(&t[8]), 1, "Cerrado: {:?}", t[8].efectos());
    let t = corre_t(&ped(), &[flujo_base(), vec![S::Descartar]].concat());
    assert_eq!(cierra_pr(&t[6]), 1, "Descartado: {:?}", t[6].efectos());
}
