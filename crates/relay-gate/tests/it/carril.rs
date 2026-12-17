#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Lane criteria (RUST-41 R6): the pure quota rule of the gate drainer.
//!
//! Replaces `scripts/tests/unit/gate/test_gate_carril_entrega.py` ::
//! `ReglaCuposTest` (deleted with `scripts/gate/lanes.py`): the caller-side
//! ordering stays in `scripts/gate/queue.py`, the rule lives here. Mapping:
//! - `test_criterio1_entrega_entra_con_merge_y_segundo_merge_no` → `criterio1_entrega_toma_carril_mientras_merge_corre`
//! - `test_criterio2_carril_cero_es_identico_a_hoy` → `criterio2_carril_cero_no_abre_cupo_extra`
//! - `test_criterio3_sin_merges_dos_entregas_usan_dos_cupos` → `criterio3_sin_merges_entregas_usan_concurrencia`
//! - cupo clamp (`cupo()`) → `cupo_cero_apaga_e_invalido_cierra`

use relay_gate::carriles::{cupo, reclamable, Pedido};

fn pedido(id: &str, tipo: &str, estado: &str, seq: u64) -> Pedido {
    Pedido {
        id: id.to_string(),
        estado: estado.to_string(),
        clase: tipo.to_string(),
        seq,
    }
}

// Criterion 1: a delivery enters while a merge runs; a second merge does not.
#[test]
fn criterio1_entrega_toma_carril_mientras_merge_corre() {
    let pedidos = vec![
        pedido("M1", "merge", "corriendo", 1),
        pedido("E1", "entrega", "encolado", 2),
        pedido("M2", "merge", "encolado", 3),
    ];
    let orden = vec!["M1".to_string(), "E1".to_string(), "M2".to_string()];
    assert_eq!(reclamable(&pedidos, 1, 1, &orden).as_deref(), Some("E1"));
    let mut ocupados = pedidos.clone();
    ocupados[1].estado = "corriendo".to_string();
    assert_eq!(reclamable(&ocupados, 1, 1, &orden), None);
}

// Criterion 2: lane 0 behaves as before (no extra quota for deliveries).
#[test]
fn criterio2_carril_cero_no_abre_cupo_extra() {
    let pedidos = vec![
        pedido("M1", "merge", "corriendo", 1),
        pedido("E1", "entrega", "encolado", 2),
    ];
    let orden = vec!["M1".to_string(), "E1".to_string()];
    assert_eq!(reclamable(&pedidos, 1, 0, &orden), None);
    let solos = vec![
        pedido("E1", "entrega", "corriendo", 1),
        pedido("E2", "entrega", "encolado", 2),
    ];
    let orden_solos = vec!["E1".to_string(), "E2".to_string()];
    assert_eq!(reclamable(&solos, 1, 0, &orden_solos), None);
    assert_eq!(
        reclamable(&solos, 2, 0, &orden_solos).as_deref(),
        Some("E2")
    );
}

// Criterion 3: without merges, two deliveries use two quota slots — with
// the machine's real config (`concurrencia = 1`, `carril = 1`), not only
// with a second general slot.
#[test]
fn criterio3_sin_merges_entregas_usan_concurrencia() {
    let pedidos = vec![
        pedido("E1", "entrega", "encolado", 1),
        pedido("E2", "entrega", "encolado", 2),
        pedido("E3", "entrega", "encolado", 3),
    ];
    let orden = vec!["E1".to_string(), "E2".to_string(), "E3".to_string()];
    assert_eq!(reclamable(&pedidos, 1, 1, &orden).as_deref(), Some("E1"));
    let mut uno = pedidos.clone();
    uno[0].estado = "corriendo".to_string();
    assert_eq!(reclamable(&uno, 1, 1, &orden).as_deref(), Some("E2"));
    let mut dos = uno.clone();
    dos[1].estado = "corriendo".to_string();
    assert_eq!(reclamable(&dos, 1, 1, &orden), None);
}

// A merge never waits behind deliveries, and two merges never run at once.
#[test]
fn un_merge_no_espera_a_las_entregas() {
    let pedidos = vec![
        pedido("E1", "entrega", "corriendo", 1),
        pedido("E2", "entrega", "corriendo", 2),
        pedido("M1", "merge", "encolado", 3),
        pedido("E3", "entrega", "encolado", 4),
    ];
    let orden = vec!["M1".to_string(), "E3".to_string()];
    assert_eq!(reclamable(&pedidos, 1, 1, &orden).as_deref(), Some("M1"));
    let dos_merges = vec![
        pedido("M1", "merge", "corriendo", 1),
        pedido("M2", "merge", "encolado", 2),
    ];
    assert_eq!(reclamable(&dos_merges, 1, 1, &["M2".to_string()]), None);
}

// Lane cap: 0 turns it off; missing falls back to the default (fail-closed).
#[test]
fn cupo_cero_apaga_e_invalido_cierra() {
    assert_eq!(cupo(None, 1), 1);
    assert_eq!(cupo(Some(0), 1), 0);
    assert_eq!(cupo(Some(2), 1), 2);
    assert_eq!(cupo(Some(-3), 1), 0);
}
