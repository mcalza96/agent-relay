use std::cell::RefCell;

use serde_json::{json, Value};

use crate::avanzar::{Contexto, Falla, Regla, FINAL};
use relay_core::json::texto_lleno;

use super::{verdadero, Mundo};

/// Line rejections the motor waits out instead of handing to the PM.
const PASAJERAS: [&str; 3] = [
    "está congelada por el PR",
    "no está observada como terminada/idle",
    "llegó al tope de",
];

/// Rule 1: delivered on a line and not integrated → `dev_worktree integrar`.
pub struct Integrar<'a> {
    pub mundo: &'a RefCell<dyn Mundo + 'a>,
}

impl Regla for Integrar<'_> {
    fn nombre(&self) -> &'static str {
        "integrar"
    }

    fn aplica(
        &mut self,
        _ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
    ) -> Result<bool, Falla> {
        let Some(nombre) = texto_lleno(entry, "linea") else {
            return Ok(false);
        };
        if texto_lleno(datos, "status") != Some("delivered") || verdadero(datos, "linea_integrada")
        {
            return Ok(false);
        }
        // Without a record there is nothing to check: `integrate` says the line is gone.
        if let Some(ln) = self.mundo.borrow().linea(nombre) {
            let viva = !matches!(
                relay_log::consultas::normalizar(texto_lleno(&ln, "status").unwrap_or("")),
                "closed" | "discarded"
            ) && texto_lleno(&ln, "directory")
                .is_some_and(|d| self.mundo.borrow().existe(d));
            if !viva {
                return Ok(false);
            }
        }
        // The ticket's truth rules: a terminal row is never integrated by itself.
        Ok(!self
            .mundo
            .borrow()
            .estado_fila(entry)
            .is_some_and(|e| FINAL.contains(&e.as_str())))
    }

    fn avanzar(
        &mut self,
        ctx: &mut Contexto,
        _entry: &Value,
        datos: &mut Value,
    ) -> Result<(), Falla> {
        let id = texto_lleno(datos, "id").unwrap_or("").to_string();
        let inbox = ctx.inbox.display().to_string();
        match self
            .mundo
            .borrow_mut()
            .relay(&["dev_worktree", "integrar", &inbox, &id])
        {
            Ok(_) => Ok(()),
            Err(Falla::Error(motivo)) if PASAJERAS.iter().any(|p| motivo.contains(p)) => {
                Err(Falla::Espera {
                    tipo: "linea".into(),
                    de: json!(texto_lleno(datos, "linea")),
                    motivo,
                })
            }
            Err(otra) => Err(otra),
        }
    }
}
