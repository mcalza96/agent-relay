use std::cell::RefCell;

use serde_json::{json, Value};

use crate::avanzar::{Contexto, Falla, Regla};
use relay_core::json::texto_lleno;

use super::Mundo;

/// Outcome of re-running the delivery early rules for one head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevisionReglas {
    /// Green: enqueue the delivery gate.
    Pasa,
    /// The tope was exceeded again: stay queued for a later tick.
    Expiro,
}

/// Rule 4: a `queued` delivery re-runs its early rules and, on pass,
/// enqueues the delivery gate (DELIVER-NATIVE-UNBLOCK C3).
///
/// A timeout is not a red: the receipt stays `queued` under a transient
/// wait and the next tick re-runs. A red is an error for the PM (the dev
/// already left with `queued`). On pass the gate is always enqueued
/// (`in_gate`), never skipped, even with green evidence.
pub struct Reglas<'a> {
    pub mundo: &'a RefCell<dyn Mundo + 'a>,
}

impl Regla for Reglas<'_> {
    fn nombre(&self) -> &'static str {
        "reglas"
    }

    fn aplica(
        &mut self,
        _ctx: &mut Contexto,
        _entry: &Value,
        datos: &mut Value,
    ) -> Result<bool, Falla> {
        Ok(crate::reacciones::revision_reglas(datos))
    }

    fn avanzar(
        &mut self,
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
    ) -> Result<(), Falla> {
        let proyecto = texto_lleno(entry, "project")
            .or_else(|| texto_lleno(datos, "project"))
            .unwrap_or("")
            .to_string();
        let base = texto_lleno(entry, "base")
            .or_else(|| texto_lleno(datos, "base"))
            .unwrap_or("")
            .to_string();
        let head = texto_lleno(datos, "commit").unwrap_or("").to_string();
        let dir = texto_lleno(entry, "directory")
            .or_else(|| texto_lleno(datos, "directory"))
            .unwrap_or(&proyecto)
            .to_string();
        let revision = self
            .mundo
            .borrow_mut()
            .reglas_entrega(&proyecto, &base, &head, &dir);
        match revision {
            Ok(RevisionReglas::Expiro) => Err(Falla::Espera {
                tipo: "transitorio".into(),
                de: Value::Null,
                motivo: "reglas excedieron el tope bajo carga; re-revisión en curso".into(),
            }),
            Err(detalle) => Err(Falla::Error(detalle)),
            Ok(RevisionReglas::Pasa) => {
                self.mundo
                    .borrow_mut()
                    .encolar_gate(ctx.inbox, entry, datos)
                    .map_err(Falla::Error)?;
                *datos = ctx.proyectar(
                    datos,
                    json!({"status": "en_gate", "commit": head}),
                    &["espera"],
                );
                Ok(())
            }
        }
    }
}
