//! Common doubles for tests: the fake session driver stays under its
//! historical name, the fake opencode service doubles the prompt seam, and
//! the contract runner checks every `Harness` the same way.
//!
//! The implementation of the driver lives in [`crate::ficticio::Ficticio`];
//! this module keeps the historical name so existing callers
//! (`relay-engine` tests) do not churn. New code uses
//! `ficticio::Ficticio` directly.

#![forbid(unsafe_code)]

pub use crate::ficticio::Ficticio as FalsoHarness;
use crate::harness_opencode::{ApiOpencode, Error};
use crate::Harness;

/// Fake opencode service: records prompts and compactions, fails on demand.
///
/// The live [`crate::harness_opencode::CliApi`] shells `opencode api ...`
/// (the CLI itself talks HTTP to the service); this double covers that
/// whole CLI surface in-process, so the contract runs with no service, no
/// binary and no clock. The quota failure spells the provider's text
/// (`usage limit reached`, as `lanzar_opencode::cuota_agotada` reads it).
#[derive(Debug, Default)]
pub struct ServicioFalso {
    /// `(session, text)` queued through `prompt`, in order.
    pub avisos: Vec<(String, String)>,
    /// Sessions compacted through `compactar`, in order.
    pub compactadas: Vec<String>,
    /// When set, every call fails with this detail.
    pub falla: Option<String>,
}

impl ServicioFalso {
    /// A service that answers every call.
    #[must_use]
    pub fn nuevo() -> Self {
        Self::default()
    }

    /// A service whose every call fails with `detalle`.
    #[must_use]
    pub fn que_falla(detalle: &str) -> Self {
        Self {
            falla: Some(detalle.to_string()),
            ..Self::default()
        }
    }

    fn llamar(&mut self, operacion: &'static str) -> Result<(), Error> {
        if let Some(detalle) = self.falla.clone() {
            return Err(Error::Api { operacion, detalle });
        }
        Ok(())
    }
}

impl ApiOpencode for ServicioFalso {
    fn prompt(&mut self, sesion: &str, texto: &str) -> Result<(), Error> {
        self.llamar("session.prompt")?;
        self.avisos.push((sesion.to_string(), texto.to_string()));
        Ok(())
    }

    fn compactar(&mut self, sesion: &str) -> Result<(), Error> {
        self.llamar("session.compact")?;
        self.compactadas.push(sesion.to_string());
        Ok(())
    }
}

/// Adapter under contract, preloaded as the contract requires (same fixture
/// as `tests/contrato.rs` used to preload inline).
#[must_use]
pub fn ficticio_para_contrato() -> crate::ficticio::Ficticio {
    crate::ficticio::Ficticio::nuevo()
        .con_sesion("buzon-1", "ses-1")
        .con_ocupada("ses-ocupada")
        .con_no_despertable("ses-quieta")
        .con_compactada("ses-1")
        .con_fallida("ses-caida", "boom")
}

/// Runs every case of the `Harness` contract over `harness`.
///
/// Returns one message per violated case; every message starts with
/// `nombre`, the adapter under test. Empty means the adapter passes.
/// Fixture the adapter needs before calling: mailbox `buzon-1` bound to
/// session `ses-1`, session `ses-ocupada` busy, session `ses-quieta`
/// opted out of wakes, session `ses-1` compacted (anchor-once condition c
/// fires), session `ses-caida` failed with `boom`, session `ses-libre`
/// plain.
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
