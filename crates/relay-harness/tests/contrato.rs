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
//! (anchor-once condition c fires), session `ses-caida` failed with `boom`,
//! session `ses-libre` plain.
//! `Ficticio` preloads exactly that in [`ficticio_para_contrato`].

use relay_harness::ficticio::Ficticio;
use relay_harness::Harness;

/// Adapter under contract, preloaded as the contract requires.
pub fn ficticio_para_contrato() -> Ficticio {
    Ficticio::nuevo()
        .con_sesion("buzon-1", "ses-1")
        .con_ocupada("ses-ocupada")
        .con_no_despertable("ses-quieta")
        .con_compactada("ses-1")
        .con_fallida("ses-caida", "boom")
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
                "buzon-1 had to give ses-1, gave {:?}",
                harness.encontrar_sesion("buzon-1")
            ),
        );
    }
    if harness.encontrar_sesion("buzon-nadie").is_some() {
        falla(
            "encontrar_sesion",
            format!(
                "mailbox without session had to give None, gave {:?}",
                harness.encontrar_sesion("buzon-nadie")
            ),
        );
    }

    if !harness.ocupada("ses-ocupada") {
        falla("ocupada", "ses-ocupada is busy and had to say true".into());
    }
    if harness.ocupada("ses-1") {
        falla("ocupada", "ses-1 is free and had to say false".into());
    }

    if !harness.despertable("ses-1") {
        falla(
            "despertable",
            "ses-1 takes notices and had to say true".into(),
        );
    }
    if harness.despertable("ses-quieta") {
        falla(
            "despertable",
            "ses-quieta takes no notices and had to say false".into(),
        );
    }

    if !harness.entregar("ses-1", "aviso-1") {
        falla("entregar", "delivering to ses-1 had to say true".into());
    }

    if harness.compacto_desde("ses-1", 1.0) != Some(true) {
        falla(
            "compacto_desde",
            format!(
                "ses-1 is compacted and had to give Some(true), gave {:?}",
                harness.compacto_desde("ses-1", 1.0)
            ),
        );
    }
    if harness.compacto_desde("ses-libre", 1.0) == Some(true) {
        falla(
            "compacto_desde",
            "ses-libre is not compacted and had to not give Some(true)".into(),
        );
    }

    if harness.sesion_fallida("ses-caida").as_deref() != Some("boom") {
        falla(
            "sesion_fallida",
            format!(
                "ses-caida failed with boom, gave {:?}",
                harness.sesion_fallida("ses-caida")
            ),
        );
    }
    if harness.sesion_fallida("ses-1").is_some() {
        falla(
            "sesion_fallida",
            "a live session is not failed and had to give None".into(),
        );
    }
    if harness.sesion_fallida("ses-desconocida").is_some() {
        falla(
            "sesion_fallida",
            "an unknown session is not failed and had to give None".into(),
        );
    }

    if harness.despertar("buzon-1", "ses-ocupada", "aviso-2") {
        falla(
            "despertar",
            "waking a busy session had to say false and not deliver".into(),
        );
    }
    if !harness.despertar("buzon-1", "ses-1", "aviso-3") {
        falla("despertar", "waking a free session had to say true".into());
    }

    fallos
}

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
