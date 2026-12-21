use std::cell::RefCell;

use serde_json::{json, Value};

use crate::avanzar::{pm_de, ticket_de, Contexto, Falla, Regla};
use relay_core::json::texto_lleno;

use crate::reglas::Mundo;

/// Rule 5: a `blocked` delivery whose awaited authorization was granted is
/// delivered by the engine itself (DELIVER-NATIVE-UNBLOCK C4).
///
/// The dev is gone: after `candados-ok` is granted for its head nobody needs
/// a new session just to run `entregar`. The receipt turns `delivered` with
/// the head and the granted authorization, and the PM gets the usual
/// `[listo]` notice. While the grant is missing the receipt stays `blocked`
/// under a quiet transient wait: no notice, the next tick re-checks.
pub struct EntregaAutorizada<'a> {
    pub mundo: &'a RefCell<dyn Mundo + 'a>,
}

impl Regla for EntregaAutorizada<'_> {
    fn nombre(&self) -> &'static str {
        crate::reacciones::ENTREGA_AUTORIZADA
    }

    fn aplica(
        &mut self,
        _ctx: &mut Contexto,
        _entry: &Value,
        datos: &mut Value,
    ) -> Result<bool, Falla> {
        Ok(crate::reacciones::entrega_bloqueada(datos))
    }

    fn avanzar(
        &mut self,
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
    ) -> Result<(), Falla> {
        let head = texto_lleno(datos, "commit").unwrap_or("").to_string();
        let tipo = texto_lleno(datos, "espera_autorizacion")
            .unwrap_or("")
            .to_string();
        let pr = datos.get("pr").and_then(Value::as_u64).filter(|n| *n > 0);
        let Some(concedida) = self
            .mundo
            .borrow_mut()
            .autorizacion_concedida(ctx.inbox, &tipo, &head, pr)
        else {
            return Err(Falla::Espera {
                tipo: "autorizacion".into(),
                de: Value::Null,
                motivo: format!("entrega bloqueada: espera {tipo} sobre {head}"),
            });
        };
        let id = texto_lleno(datos, "id").unwrap_or("").to_string();
        let ticket = ticket_de(entry, datos, &id).to_string();
        let pm = pm_de(entry, datos, ctx.po).to_string();
        *datos = ctx.proyectar(
            datos,
            json!({"status": "delivered", "commit": head, "autorizacion": concedida}),
            &["espera"],
        );
        ctx.efectos.avisar(
            &pm,
            &ticket,
            Some("entrega:autorizada"),
            &format!("[listo] {ticket} {head} entregado con autorización {tipo}"),
        );
        Ok(())
    }
}
