//! The harness of a receipt, by name: the one place that maps the receipt's
//! `harness` field to an adapter, so the engine never names a harness (R2).

use crate::cli_harness::CliHarness;
use crate::lanzar_opencode::Lanzar;
use crate::Harness;
use std::path::{Path, PathBuf};

/// The claude CLI binary the receipts' devs run under.
#[must_use]
pub fn binario_claude() -> String {
    "claude".to_string()
}

/// The CLI binary `harness` launches: the port answers for every adapter, so
/// the engine asks here instead of matching names.
#[must_use]
pub fn binario_de(harness: &str) -> String {
    match harness {
        "claude" => binario_claude(),
        "grok" => "grok".to_string(),
        _ => crate::lanzar_opencode::binario(),
    }
}

/// The [`Lanzar`] adapter of `harness`. The port owns the name-to-adapter
/// map: a new harness is registered here, never as another branch in the
/// engine. Empty or unknown means opencode, the default.
#[must_use]
pub fn lanzar_con(harness: &str, binario: &str, skill: &Path) -> Box<dyn Lanzar> {
    match harness {
        "claude" => Box::new(crate::lanzar_claude::LanzarClaude::real(skill, binario)),
        "grok" => Box::new(CliHarness::grok(
            binario,
            skill.join("adapters/grok/hook.js"),
        )),
        _ => Box::new(crate::lanzar_opencode::LanzarOpencode),
    }
}

/// Stops `sesion` through the harness the receipt of `pedido` names (empty
/// means opencode, the default). A harness without an interrupt answers with
/// its reason; the drainer logs it to `motor.log`.
pub fn detener_de_recibo(harness: &str, sesion: &str, pedido: &str) -> Result<(), String> {
    detener_con(harness, &binario_claude(), sesion, pedido)
}

/// [`detener_de_recibo`] with the claude binary injected (test doubles).
pub fn detener_con(
    harness: &str,
    binario_claude: &str,
    sesion: &str,
    pedido: &str,
) -> Result<(), String> {
    match harness {
        // Opencode also kills the `opencode run` marked with the pedido.
        "" | "opencode" => crate::sesion::detener_sesion_opencode(sesion, pedido),
        "claude" => {
            CliHarness::claude(binario_claude, PathBuf::new(), Box::new(|_| None)).detener(sesion)
        }
        "codex" => CliHarness::codex("codex").detener(sesion),
        "grok" => CliHarness::grok("grok", PathBuf::new()).detener(sesion),
        otro => Err(format!("el harness {otro} no soporta interrumpir")),
    }
}
