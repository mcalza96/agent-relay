//! The register brake: one verdict over two derivations.
//!
//! Ports `scripts/board/brake_state.py` (`veredicto`, `revisar` shape and
//! `_nota_revision`): the caller materializes both code trees and derives
//! both state maps; this module only decides `(estado, nota)`. No IO.
#![forbid(unsafe_code)]

/// A missing verdict: the queue already knows how to requeue this text.
pub const SIN_VEREDICTO: &str = "sin veredicto";
/// Note prefix of the no-regression brake.
pub const PREFIJO: &str = "ESTADO-SIN-RETROCESO";
/// Infrastructure-error prefix (both sides attempted, main failed).
pub const PREFIJO_ERROR: &str = "ESTADO-SIN-RETROCESO-ERROR (infraestructura)";

/// Whether the failure is transient (timeout, `git archive` down, `OSError`).
pub fn es_pasajero(mensaje: &str) -> bool {
    let m = mensaje.to_lowercase();
    m.contains("timeout")
        || m.contains("timed out")
        || m.contains("git archive")
        || m.contains("calledprocesserror")
        || m.contains("oserror")
        || m.contains("connection")
        || m.contains("temporal")
}

/// The single `(estado, nota)` decision (`brake_state.veredicto`).
pub fn veredicto(
    error_main: Option<&str>,
    error_head: Option<&str>,
    nota_base: &str,
    retrocedidos: &[String],
    estado_ok: &str,
) -> (String, String) {
    if error_main.is_some() || error_head.is_some() {
        let pasajero = error_main.is_some_and(es_pasajero) || error_head.is_some_and(es_pasajero);
        if pasajero {
            let mut lados = Vec::new();
            if let Some(e) = error_main {
                lados.push(format!("main: {e}"));
            }
            if let Some(e) = error_head {
                lados.push(format!("head: {e}"));
            }
            return (
                "error".to_string(),
                format!("{PREFIJO}: {SIN_VEREDICTO} ({})", lados.join("; ")),
            );
        }
        if error_main.is_none() {
            let causa = error_head.unwrap_or("(sin causa)");
            return (
                "rojo".to_string(),
                format!("{PREFIJO}: el head no deriva: {causa}"),
            );
        }
        let causa_main = error_main.unwrap_or("(sin causa)");
        let mut nota = format!("{PREFIJO_ERROR}: main no deriva: {causa_main}");
        if let Some(e) = error_head {
            nota.push_str(&format!("; head tampoco: {e}"));
        }
        return ("error".to_string(), nota);
    }
    if !retrocedidos.is_empty() {
        if !estado_ok.trim().is_empty() {
            return ("ok".to_string(), nota_base.to_string());
        }
        return (
            "rojo".to_string(),
            format!("{nota_base}: repite con --estado-ok del PO"),
        );
    }
    ("ok".to_string(), nota_base.to_string())
}

/// The gate row note (`status._nota_revision`).
pub fn nota_revision(
    comparados: usize,
    retrocedidos: &[String],
    omitido: Option<&str>,
    estado_ok: Option<&str>,
) -> String {
    let mut nota = format!(
        "{PREFIJO}: comparados={comparados} retrocedidos={}",
        retrocedidos.len()
    );
    if let Some(o) = omitido.filter(|o| !o.trim().is_empty()) {
        nota.push_str(&format!(" omitido={o}"));
    }
    if !retrocedidos.is_empty() {
        nota.push_str(&format!(" ({})", retrocedidos.join(", ")));
    }
    if let Some(ok) = estado_ok.filter(|o| !o.trim().is_empty()) {
        nota.push_str(&format!(" estado-ok={ok}"));
    }
    nota
}
