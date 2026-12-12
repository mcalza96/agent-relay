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
use crate::verdict::{to_result, Verdict};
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

/// Append-only in-memory book; disk is `relay-log` business.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Book {
    events: Vec<GateFinished>,
}

impl Book {
    /// Empty book.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Rehydrate from already-read events (bridge entry).
    #[must_use]
    pub fn from_events(events: Vec<GateFinished>) -> Self {
        Self { events }
    }

    /// Append an event and return its index (for the notice key).
    ///
    /// Events without a stamp get the current time: only explicit stamps
    /// survive, so a freshly recorded event never archives right away.
    pub fn finish(&mut self, mut event: GateFinished) -> usize {
        if event.recorded_at == 0 {
            event.recorded_at = relay_core::entorno::epoch_now() as u64;
        }
        self.events.push(event);
        self.events.len() - 1
    }

    /// Events, in arrival order.
    #[must_use]
    pub fn events(&self) -> &[GateFinished] {
        &self.events
    }

    /// Project each event into a lightweight gate row.
    #[must_use]
    pub fn project(&self) -> Vec<GateRow> {
        self.events.iter().map(GateRow::from_event).collect()
    }
}

/// Lightweight gate row projected from one finished event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateRow {
    pub sha: String,
    pub tree: String,
    pub result: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attribution: Option<String>,
    pub failures: Vec<String>,
    pub tests: Count,
    pub mode: String,
}

/// Test count of the projected row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Count {
    pub ran: usize,
    pub failed: usize,
}

impl GateRow {
    /// Project one event; a red keeps its attribution.
    #[must_use]
    pub fn from_event(event: &GateFinished) -> Self {
        let (attribution, failures) = match &event.verdict {
            Verdict::Red { attribution, tests } => (
                Some(attribution.name().to_string()),
                tests.iter().map(|t| t.as_str().to_string()).collect(),
            ),
            Verdict::NoVerdict { .. } | Verdict::Green => (None, Vec::new()),
        };
        let failed = failures.len();
        let mode = match event.origin {
            Origin::Run => "completa",
            Origin::Cache { .. } => "cache",
            Origin::Incremental { .. } => "incremental",
        };
        Self {
            sha: event.tree.as_str().to_string(),
            tree: event.tree.as_str().to_string(),
            result: to_result(&event.verdict).to_string(),
            attribution,
            failures,
            tests: Count {
                ran: failed,
                failed,
            },
            mode: mode.to_string(),
        }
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
    use crate::verdict::{Attribution, TestId};

    fn event() -> GateFinished {
        GateFinished {
            tree: ArbolId::nuevo("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").expect("tree"),
            verdict: Verdict::Red {
                attribution: Attribution::Base,
                tests: vec![TestId::new("mod > two").expect("id")],
            },
            origin: Origin::Run,
            recorded_at: 0,
        }
    }

    #[test]
    fn projected_red_keeps_attribution() {
        let row = GateRow::from_event(&event());
        assert_eq!(row.attribution.as_deref(), Some("Base"));
        assert_eq!(row.failures, vec!["mod > two".to_string()]);
        assert_eq!(row.mode, "completa");
    }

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
