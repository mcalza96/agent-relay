use std::cell::RefCell;
use std::path::Path;

use serde_json::{json, Value};

use crate::avanzar::{pm_de, ticket_de, Contexto, Falla, Regla};
use relay_core::json::texto_lleno;

use super::Mundo;

/// Rule 3: launched without commit nor dev → declares what it waits for.
pub struct Reanudar<'a> {
    pub mundo: &'a RefCell<dyn Mundo + 'a>,
    decision: Option<crate::reacciones::Resume>,
}

impl<'a> Reanudar<'a> {
    pub fn new(mundo: &'a RefCell<dyn Mundo + 'a>) -> Self {
        Self {
            mundo,
            decision: None,
        }
    }
}

/// Dedup key of the `resume:sin-causa` notice. The pedido is part of it so
/// two orders of the same ticket never share one notice (and one key never
/// retires the other's).
fn clave_sin_causa(pedido: &str) -> String {
    format!("resume:sin-causa:{pedido}")
}

/// ENCARGO-RESUELTO-AL-ENTREGAR: once the pedido is no longer stopped, the
/// `resume:sin-causa` notice stops being pending in the PM's mailbox. The
/// notice is found by its fact key in `buzon_claves`, never by its text: the
/// unread row of that `M-NNN` is annotated and acked like a superseded fact
/// (`reemplazar`). A notice the PM already read, or none, is left alone.
pub(crate) fn resolver_encargo(inbox: &Path, pm: &str, ticket: &str, pedido: &str, cuando: &str) {
    let Ok(buzon) = relay_notify::mailbox::Mailbox::new(inbox, pm) else {
        return;
    };
    let clave = relay_notify::mailbox::Key {
        ticket: ticket.to_string(),
        event: clave_sin_causa(pedido),
        recipient: pm.to_string(),
    };
    let Ok(base) = relay_log::conectar(&relay_log::ruta_db(inbox)) else {
        return;
    };
    let Ok(Some(mid)) = relay_log::buzon::clave_registrada(&base, &clave.text()) else {
        return;
    };
    let _ = buzon.anotar_no_leido(&mid, "sistema: pedido ya no está detenido", cuando);
}

fn salidas(inbox: &Path, entry: &Value, pid: &str, ticket: &str, motivo: &str) -> String {
    let pm = texto_lleno(entry, "pm").unwrap_or("");
    format!(
        "relanza con `relay inbox lanzar {i} --pm {pm} --ticket {ticket} --retry --causa CAUSA` \
         o descarta con `relay dev_worktree descartar {i} --pedido {pid} --causa CAUSA` \
         (CAUSA de la lista cerrada: {causas}; contexto: {motivo})",
        i = inbox.display(),
        causas = relay_log::choice_syntax()
    )
}

impl Regla for Reanudar<'_> {
    fn nombre(&self) -> &'static str {
        crate::reacciones::RESUME
    }

    fn aplica(
        &mut self,
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
    ) -> Result<bool, Falla> {
        self.decision = None;
        let propia = datos
            .get("espera")
            .and_then(|e| e.get("regla"))
            .and_then(Value::as_str)
            == Some(crate::reacciones::RESUME);
        if texto_lleno(datos, "status") != Some("lanzado") && !propia {
            return Ok(false);
        }
        let proyecto = texto_lleno(entry, "project")
            .or_else(|| texto_lleno(datos, "project"))
            .unwrap_or("");
        let nulo = Value::Null;
        let de = entry
            .get("de")
            .or_else(|| entry.get("dependencias_abiertas"))
            .unwrap_or(&nulo);
        // The clock starts at the launch record (`entry.ts`, written when the
        // dev's session appears), not at `created`: time spent queued behind
        // a resource guard is not a stopped dev.
        // First stamp that parses: an unreadable one never stops the clock
        // (2026-12-10: the log's `-03:00` stamp read as None, so no dev
        // was ever resumed).
        let inicio = [entry.get("ts"), datos.get("created"), datos.get("ts")]
            .into_iter()
            .flatten()
            .find_map(|v| {
                v.as_f64()
                    .or_else(|| v.as_str().and_then(relay_core::epoch_of).map(|e| e as f64))
            });
        let sesion = datos
            .get("session")
            .filter(|s| !s.is_null())
            .or_else(|| entry.get("session"))
            .cloned()
            .unwrap_or(Value::Null);
        let harness = entry
            .get("harness")
            .or_else(|| datos.get("harness"))
            .cloned()
            .unwrap_or(Value::Null);
        let datos_min = json!({
            "status": datos.get("status"), "commit": datos.get("commit"),
            "resume_enviado": datos.get("resume_enviado"), "espera": datos.get("espera"),
        });
        let mut entrada = crate::reacciones::Entrada {
            datos: &datos_min,
            de,
            // The launcher records the session in the launch record; the
            // receipt may not carry it.
            vivo: self
                .mundo
                .borrow()
                .sesion_viva(&json!({ "session": sesion, "harness": harness })),
            actividad: false,
            inicio,
            ahora: ctx.ahora,
            tope_s: self.mundo.borrow().tope_detenido_s(proyecto),
        };
        self.decision = crate::reacciones::resume(&entrada);
        // El «detenido sin commit ni dependencia abierta» solo abre encargo
        // si de verdad no queda vida: un commit sin entregar o un `entregar`
        // vivo del pedido lo desmienten (M-20195). La sonda corre solo cuando
        // el aviso saldría, nunca por cada pedido lanzado en cada tick.
        if matches!(
            self.decision,
            Some(crate::reacciones::Resume::Esperar { de: None })
        ) {
            let mundo = self.mundo.borrow();
            // Un commit sin entregar (de cualquier edad) o un `entregar` vivo
            // desmienten el «sin commit»: hay trabajo esperando entrega.
            entrada.actividad =
                mundo.recent_activity(entry, datos) || mundo.trabajo_en_disco(entry, datos);
            drop(mundo);
            self.decision = crate::reacciones::resume(&entrada);
        }
        Ok(self.decision.is_some())
    }

    fn avanzar(
        &mut self,
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
    ) -> Result<(), Falla> {
        let id = texto_lleno(datos, "id").unwrap_or("").to_string();
        let ticket = ticket_de(entry, datos, &id).to_string();
        let pm = pm_de(entry, datos, ctx.po).to_string();
        match self.decision.take() {
            Some(crate::reacciones::Resume::Retomar { de }) => {
                *datos = ctx.proyectar(datos, json!({"resume_enviado": de}), &["espera"]);
                let motivo = format!("dependencia {de} resuelta");
                let texto = format!(
                    "[encargo] {ticket}: {id} esperaba {de} (cerrado); {}",
                    salidas(ctx.inbox, entry, &id, &ticket, &motivo)
                );
                ctx.efectos
                    .avisar(&pm, &ticket, Some("resume:retomar"), &texto);
            }
            // COMPROMISO C3: a dev whose turn ended without delivering is
            // no longer resumed here; the dev rung of the commitments
            // ladder pushes its mailbox (and escalates to the PM). This
            // rule only declares the wait, for harness devs too.
            Some(crate::reacciones::Resume::Esperar { de }) => {
                let tipo = if de.is_some() { "ticket" } else { "sin-causa" };
                let espera = json!({"regla": crate::reacciones::RESUME, "tipo": tipo,
                                    "de": de, "desde": ctx.ahora, "commit": Value::Null});
                *datos = ctx.proyectar(datos, json!({"espera": espera}), &[]);
                if de.is_none() {
                    let motivo = "pedido detenido sin commit ni dependencia abierta";
                    let texto = format!(
                        "[encargo] {ticket}: {id} {motivo}; {}",
                        salidas(ctx.inbox, entry, &id, &ticket, motivo)
                    );
                    let clave = clave_sin_causa(&id);
                    ctx.efectos.avisar(&pm, &ticket, Some(&clave), &texto);
                }
            }
            None => {}
        }
        Ok(())
    }
}
