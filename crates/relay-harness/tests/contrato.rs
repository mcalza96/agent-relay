//! Contract test every `Harness` implementation must pass (RUST-90, family L).
//!
//! The cases live in [`relay_harness::testkit::verificar_contrato`] so each
//! adapter runs the same runner; this file keeps the reference run over
//! [`Ficticio`] plus the negative run that proves the runner catches every
//! breakage and names the adapter.

use relay_harness::testkit::{ficticio_para_contrato, verificar_contrato};
use relay_harness::Harness;

#[test]
fn contrato_pasa_con_ficticio() {
    let mut ficticio = ficticio_para_contrato();
    assert_eq!(
        verificar_contrato("ficticio", &mut ficticio),
        Vec::<String>::new()
    );
    assert!(ficticio
        .entregados()
        .contains(&("ses-1".to_string(), "aviso-1".to_string())));
    assert!(ficticio
        .entregados()
        .contains(&("ses-1".to_string(), "aviso-3".to_string())));
    assert!(!ficticio
        .entregados()
        .iter()
        .any(|(sesion, _)| sesion == "ses-ocupada"));
}

/// Double that breaks every method on purpose: the contract must catch
/// each break and name the adapter while doing it.
struct Roto;

impl Harness for Roto {
    fn encontrar_sesion(&self, _buzon: &str) -> Option<String> {
        None
    }

    fn ocupada(&self, _sesion: &str) -> bool {
        false
    }

    fn despertable(&self, _sesion: &str) -> bool {
        false
    }

    fn entregar(&mut self, _sesion: &str, _aviso: &str) -> bool {
        false
    }

    fn compacto_desde(&self, _sesion: &str, _ts: f64) -> Option<bool> {
        Some(true)
    }
}

#[test]
fn un_fallo_del_contrato_nombra_al_adapter() {
    let mut roto = Roto;
    let fallos = verificar_contrato("roto", &mut roto);
    for metodo in [
        "encontrar_sesion",
        "ocupada",
        "despertable",
        "entregar",
        "compacto_desde",
        "sesion_fallida",
        "despertar",
    ] {
        assert!(
            fallos.iter().any(|f| f.contains(metodo)),
            "the contract did not catch the breakage of {metodo}: {fallos:?}"
        );
    }
    assert!(
        fallos.iter().all(|f| f.contains("roto")),
        "every failure must name the adapter: {fallos:?}"
    );
}
