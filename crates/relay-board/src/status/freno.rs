//! The record brake: verdict and gate row.
#![forbid(unsafe_code)]

use super::{PREFIJO, PREFIJO_ERROR, SIN_VEREDICTO};

/// One side of the no-regression derivation that failed to materialize.
#[derive(Debug, Clone, Default)]
pub struct FalloLado {
    /// The child timed out or `git archive` fell over: the queue retries.
    pub pasajero: bool,
    /// The last line of the error: the cause, not the whole traceback.
    pub mensaje: String,
}

/// The single verdict of the record brake (`veredicto`).
#[must_use]
pub fn veredicto(
    error_main: Option<&FalloLado>,
    error_head: Option<&FalloLado>,
    nota_base: &str,
    retrocedidos: &[String],
    estado_ok: &str,
) -> (String, String) {
    if error_main.is_some() || error_head.is_some() {
        let pasajero =
            error_main.is_some_and(|e| e.pasajero) || error_head.is_some_and(|e| e.pasajero);
        if pasajero {
            let mut lados = Vec::new();
            if let Some(e) = error_main {
                lados.push(format!("main: {}", e.mensaje));
            }
            if let Some(e) = error_head {
                lados.push(format!("head: {}", e.mensaje));
            }
            return (
                "error".to_string(),
                format!("{PREFIJO}: {SIN_VEREDICTO} ({})", lados.join("; ")),
            );
        }
        if error_main.is_none() {
            let causa = error_head.map(|e| e.mensaje.as_str()).unwrap_or("");
            return (
                "rojo".to_string(),
                format!("{PREFIJO}: el head no deriva: {causa}"),
            );
        }
        let causa_main = error_main.map(|e| e.mensaje.as_str()).unwrap_or("");
        let mut nota = format!("{PREFIJO_ERROR}: main no deriva: {causa_main}");
        if let Some(e) = error_head {
            nota.push_str(&format!("; head tampoco: {}", e.mensaje));
        }
        return ("error".to_string(), nota);
    }
    if !retrocedidos.is_empty() {
        if estado_ok.is_empty() {
            return (
                "rojo".to_string(),
                format!("{nota_base}: repite con --estado-ok del PO"),
            );
        }
        return ("ok".to_string(), nota_base.to_string());
    }
    ("ok".to_string(), nota_base.to_string())
}

/// The gate row of the no-regression check (`_nota_revision`).
#[must_use]
pub fn nota_revision(
    comparados: usize,
    omitido: Option<&str>,
    retrocedidos: &[String],
    estado_ok: &str,
) -> String {
    let mut nota = format!(
        "{PREFIJO}: comparados={comparados} retrocedidos={}",
        retrocedidos.len()
    );
    if let Some(omitido) = omitido.filter(|o| !o.is_empty()) {
        nota.push_str(&format!(" omitido={omitido}"));
    }
    if !retrocedidos.is_empty() {
        nota.push_str(&format!(" ({})", retrocedidos.join(", ")));
    }
    if !estado_ok.is_empty() {
        nota.push_str(&format!(" estado-ok={estado_ok}"));
    }
    nota
}
