//! Contract test every `Harness` implementation must pass (RUST-90, family L).
//!
//! Each trait method arrives with its case here. The contract passes with
//! the reference double [`Ficticio`]; any violation fails with a message
//! naming the adapter under test, so a red run tells which adapter broke
//! and on which method.
//!
//! Fixture the adapter needs before [`verificar_contrato`]:
//! mailbox `buzon-1` bound to session `ses-1`, session `ses-ocupada` busy,
//! session `ses-quieta` opted out of wakes, session `ses-1` compacted
//! (anchor-once condition c fires), session `ses-libre` plain.
//! `Ficticio` preloads exactly that in [`ficticio_para_contrato`].

use relay_harness::Harness;
use relay_harness::ficticio::Ficticio;

/// Adapter under contract, preloaded as the contract requires.
pub fn ficticio_para_contrato() -> Ficticio {
    Ficticio::nuevo()
        .con_sesion("buzon-1", "ses-1")
        .con_ocupada("ses-ocupada")
        .con_no_despertable("ses-quieta")
        .con_compactada("ses-1")
}

/// Runs every case of the contract over `harness`.
///
/// Returns one message per violated case; every message starts with
/// `nombre`, the adapter under test. Empty means the adapter passes.
pub fn verificar_contrato<H: Harness>(nombre: &str, harness: &mut H) -> Vec<String> {
    let mut fallos = Vec::new();
    let mut falla = |metodo: &str, detalle: String| {
        fallos.push(format!("{nombre} [{metodo}]: {detalle}"));
    };

    if harness.encontrar_sesion("buzon-1").as_deref() != Some("ses-1") {
        falla(
            "encontrar_sesion",
            format!(
                "buzon-1 debia dar ses-1, dio {:?}",
                harness.encontrar_sesion("buzon-1")
            ),
        );
    }
    if harness.encontrar_sesion("buzon-nadie").is_some() {
        falla(
            "encontrar_sesion",
            format!(
                "buzon sin sesion debia dar None, dio {:?}",
                harness.encontrar_sesion("buzon-nadie")
            ),
        );
    }

    if !harness.ocupada("ses-ocupada") {
        falla("ocupada", "ses-ocupada esta ocupada y debia decir true".into());
    }
    if harness.ocupada("ses-1") {
        falla("ocupada", "ses-1 esta libre y debia decir false".into());
    }

    if !harness.despertable("ses-1") {
        falla("despertable", "ses-1 acepta avisos y debia decir true".into());
    }
    if harness.despertable("ses-quieta") {
        falla(
            "despertable",
            "ses-quieta no acepta avisos y debia decir false".into(),
        );
    }

    if !harness.entregar("ses-1", "aviso-1") {
        falla("entregar", "entregar a ses-1 debia decir true".into());
    }

    if harness.compacto_desde("ses-1", 1.0) != Some(true) {
        falla(
            "compacto_desde",
            format!(
                "ses-1 compacto y debia dar Some(true), dio {:?}",
                harness.compacto_desde("ses-1", 1.0)
            ),
        );
    }
    if harness.compacto_desde("ses-libre", 1.0) == Some(true) {
        falla(
            "compacto_desde",
            "ses-libre no compacto y no debia dar Some(true)".into(),
        );
    }

    if harness.despertar("buzon-1", "ses-ocupada", "aviso-2") {
        falla(
            "despertar",
            "despertar ocupado debia decir false y no entregar".into(),
        );
    }
    if !harness.despertar("buzon-1", "ses-1", "aviso-3") {
        falla("despertar", "despertar libre debia decir true".into());
    }

    fallos
}

#[test]
fn contrato_pasa_con_ficticio() {
    let mut ficticio = ficticio_para_contrato();
    assert_eq!(verificar_contrato("ficticio", &mut ficticio), Vec::<String>::new());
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
        "despertar",
    ] {
        assert!(
            fallos.iter().any(|f| f.contains(metodo)),
            "el contrato no atrapo la rotura de {metodo}: {fallos:?}"
        );
    }
    assert!(
        fallos.iter().all(|f| f.contains("roto")),
        "todo fallo debe nombrar al adapter: {fallos:?}"
    );
}
