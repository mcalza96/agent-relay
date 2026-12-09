//! Contract test every `Harness` implementation must pass (RUST-90, family L).
//!
//! Each trait method arrives with its case here. The contract passes with
//! the reference double [`Ficticio`]; any violation fails with a message
//! naming the adapter under test, so a red run tells which adapter broke
//! and on which method. The runner lives in [`testkit`][relay_harness::testkit]
//! so every adapter test shares it (no twin); this file keeps the reference
//! run and the naming check.
//!
//! Fixture the adapter needs before [`verificar_contrato`]:
//! mailbox `buzon-1` bound to session `ses-1`, session `ses-ocupada` busy,
//! session `ses-quieta` opted out of wakes, session `ses-1` compacted
//! (anchor-once condition c fires), session `ses-caida` failed with `boom`,
//! session `ses-libre` plain.
//! [`ficticio_para_contrato`] preloads exactly that.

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
