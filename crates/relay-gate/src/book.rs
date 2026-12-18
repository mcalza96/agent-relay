//! Gate book: one finished run, as an event.
//!
//! `GateFinished` is the in-memory fact. It is recorded as a
//! `gate.finished` event in `eventos.db` through `relay-log` (the single
//! writer); no file carries gate results any more, and retention over the
//! events is a query criterion (`relay_log::gate_rows_since`), not a
//! second archive copy.

use relay_core::ids::ArbolId;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::delivery;
use crate::evidencia::{rojo_real, FilaJuez};
use crate::verdict::Verdict;
use crate::Origin;

/// Stable type name of the event in the record (owned by `relay-log`).
pub const KIND: &str = relay_log::gate::TIPO;

/// One gate finished over a tree, with verdict and origin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateFinished {
    /// Gated tree: the only gate identity (`MODULOS.md` §2.3).
    pub tree: ArbolId,
    /// Green, attributed red or missing verdict.
    pub verdict: Verdict,
    /// Full run, cache from another tree or incremental run.
    pub origin: Origin,
    /// Seconds since epoch when the engine recorded the event (retention key).
    #[serde(default)]
    pub recorded_at: u64,
}

impl GateFinished {
    /// Type name for the event record.
    #[must_use]
    pub const fn kind() -> &'static str {
        KIND
    }
}

/// Whether a gate row is a registered verdict (harvestable).
///
/// The queue harvest (`cola_estado::cosechar`) only trusts these: a green row
/// by the single judge (`delivery::green`) lifts to `ok`; a real red
/// (`evidencia::rojo_real`) lifts to `rojo`. Infrastructure rows
/// (`sin-resultados`, `tope`, `error`, …) are never verdicts, so a request
/// without one keeps asking for its retry instead of inventing green.
/// Returns the queue state and the book detail (empty clears the stale one).
#[must_use]
pub fn veredicto_cosechable(fila: &Value) -> Option<(String, String)> {
    let mapa = fila.as_object()?;
    if delivery::green(mapa) {
        return Some(("ok".to_string(), detalle_libro(fila)));
    }
    if rojo_real(&FilaJuez::desde_valor(fila)) {
        return Some(("rojo".to_string(), detalle_libro(fila)));
    }
    None
}

/// Book `motivo`, else `detalle`, else empty (an `ok` clears the stale text).
fn detalle_libro(fila: &Value) -> String {
    fila.get("motivo")
        .or_else(|| fila.get("detalle"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn solo_un_veredicto_real_se_cosecha() {
        let verde = serde_json::json!({"resultado":"ok-incremental","sha":"abc","modo":"incremental",
            "tests":{"corridos":10,"fallidos":0,"errores":0,"saltados":0},"fallos":[]});
        assert_eq!(
            veredicto_cosechable(&verde).map(|(estado, _)| estado),
            Some("ok".to_string())
        );
        let roja = serde_json::json!({"resultado":"rojo","sha":"abc","modo":"completa",
            "salida_por_hilo":true,"duracion_s":5,
            "tests":{"corridos":10,"fallidos":1,"errores":0,"saltados":0},
            "fallos":["m > t"],"motivo":"1 fallo"});
        assert!(matches!(veredicto_cosechable(&roja), Some((estado, _)) if estado == "rojo"));
        let infra = serde_json::json!({"resultado":"rojo","sha":"abc","modo":"incremental",
            "motivo":"sin-resultados","tests":null,"fallos":null});
        assert_eq!(veredicto_cosechable(&infra), None);
    }
}
