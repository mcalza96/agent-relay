//! Board cells with multi-byte chars (`ó`, `ñ`) must not panic the planner
//! (portafolio-gestion, 2026-12-05: `espera.rs` sliced inside an `ó`).

use relay_engine_base::lanzables::deps::deps_fila;
use relay_engine_base::lanzables::espera::resolver_espera;
use std::collections::BTreeSet;

#[test]
fn a_depends_cell_with_accents_does_not_panic_the_wait_parser() {
    let vacio = BTreeSet::new();
    let (esperas, aviso) = resolver_espera(
        "decisión pendiente; espera: merge:#12",
        &vacio,
        &vacio,
        &BTreeSet::new(),
        &vacio,
        &vacio,
        None,
    );
    assert_eq!(esperas.len(), 1);
    assert_eq!(aviso, None);
}

#[test]
fn a_depends_cell_with_accents_does_not_panic_the_deps_parser() {
    let deps = deps_fila(
        "revisión del diseño; depende: AB-1",
        "AB-2",
        &BTreeSet::new(),
    );
    assert_eq!(deps, vec!["AB-1".to_string()]);
}
