//! The harness of a receipt, by name: the one place that maps the receipt's
//! `harness` field to an adapter, so the engine never names a harness (R2).

use crate::cli_harness::CliHarness;
use crate::Harness;
use std::path::PathBuf;

/// The claude CLI binary the receipts' devs run under.
#[must_use]
pub fn binario_claude() -> String {
    "claude".to_string()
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
        otro => Err(format!("el harness {otro} no soporta interrumpir")),
    }
}
