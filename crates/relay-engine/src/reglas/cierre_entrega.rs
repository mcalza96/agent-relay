use std::cell::RefCell;

use serde_json::{json, Value};

use crate::avanzar::{Contexto, Falla, Regla};
use relay_core::estado::Estado;
use relay_core::json::texto_lleno;
use relay_request::recibo_escritor::CIERRE_EN;

use crate::reglas::Mundo;

/// Closure after the delivery (DEV-VIDA-INTENTO point 2).
///
/// Recording `Entregado` stamps `cierre_en = delivery + grace` on the
/// receipt in the same write (`recibo_escritor::sellar_cierre`). Past it, a
/// dev that still lives idle between turns (its session closed, its
/// recorded process still running) is stopped through the one stop door
/// (`detencion::detener`, DETENER-CON-PRUEBA). A dev in a turn is never cut:
/// the closure moves to `now + grace` on every pass that sees the turn, so
/// the count restarts once it goes idle. A dead dev, or one whose turn the
/// harness cannot report, is left alone (it has nothing to stop, or it ends
/// with its own turn).
pub struct CierreEntrega<'a> {
    pub mundo: &'a RefCell<dyn Mundo + 'a>,
}

impl CierreEntrega<'_> {
    /// The receipt records a delivery the machine has not ended: `Entregado`
    /// up to the merge (final receipts never reach the rules; `Caido`,
    /// `Devuelto` and the rest already stop their session by transition).
    fn entregado(datos: &Value) -> bool {
        let estado = texto_lleno(datos, "status").unwrap_or("");
        matches!(
            Estado::desde_legacy(estado, ""),
            Ok(Estado::Entregado
                | Estado::EnRevision
                | Estado::PrAbierta { .. }
                | Estado::Approved { .. }
                | Estado::Mergeado)
        )
    }

    fn vencido(datos: &Value, ahora: f64) -> bool {
        datos
            .get(CIERRE_EN)
            .and_then(Value::as_f64)
            .is_some_and(|en| ahora >= en)
    }

    fn detenido(datos: &Value) -> bool {
        texto_lleno(datos, "detencion") == Some(crate::detencion::DETENIDO)
    }
}

impl Regla for CierreEntrega<'_> {
    fn nombre(&self) -> &'static str {
        "cierre-entrega"
    }

    fn aplica(
        &mut self,
        ctx: &mut Contexto,
        _entry: &Value,
        datos: &mut Value,
    ) -> Result<bool, Falla> {
        Ok(Self::entregado(datos)
            && Self::vencido(datos, ctx.ahora)
            && !Self::detenido(datos)
            && self.mundo.borrow().dev_ocioso(datos).is_some())
    }

    fn avanzar(
        &mut self,
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
    ) -> Result<(), Falla> {
        let ocioso = self.mundo.borrow().dev_ocioso(datos);
        match ocioso {
            None => Ok(()),
            // In a turn: the count restarts, it never cuts a running turn.
            Some(false) => {
                let proyecto = texto_lleno(entry, "project")
                    .or_else(|| texto_lleno(datos, "project"))
                    .unwrap_or("");
                let gracia = self.mundo.borrow().tope_cierre_s(proyecto);
                let mut campos = serde_json::Map::new();
                campos.insert(CIERRE_EN.into(), json!((ctx.ahora + gracia).round()));
                *datos = ctx.proyectar(datos, Value::Object(campos), &[]);
                Ok(())
            }
            Some(true) => {
                let id = texto_lleno(datos, "id").unwrap_or("").to_string();
                // An unproven stop already wrote `detencion_incierta` and told
                // the PM once (`detencion::anotar`); the next pass retries.
                if let Err(razon) = self.mundo.borrow().detener_dev(&id, datos) {
                    eprintln!("cierre-entrega: {id} sin detener ({razon})");
                }
                Ok(())
            }
        }
    }
}
