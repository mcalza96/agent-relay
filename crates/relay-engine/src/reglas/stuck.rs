use std::cell::RefCell;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::avanzar::{pm_de, ticket_de, Contexto, Falla, Regla};
use relay_core::json::texto_lleno;

use crate::reglas::Mundo;

/// Rule 0: a transitory receipt past its owner-wide deadline leaves limbo
/// alone (RECIBO-ATASCADO).
///
/// `encolado` with no queue file behind it and `en_gate` with no live gate
/// row and no green verdict become `descartado` with reason
/// `atascado: <state> <timeout>` and one notice to the PM. A `lanzado`
/// with a dead dev moves to `Caido` by event (status `sin_entrega`) after
/// the short dead-dev grace instead of 6 h: with work on disk the PM gets
/// one `[encargo]` naming the rescued path and nothing is discarded
/// (DEV-MUERTO-PRONTO, DEV-INTERRUMPIDO-CAIDO), with a clean tree the
/// normal sweep notice goes out. The row keeps deriving from receipts, so
/// dependents unblock with no human. Legitimate waits keep their receipt:
/// a queued request (quota or dependency), a live dev, a live gate row, or
/// a green gate awaiting register/signature.
pub struct Stuck<'a> {
    pub mundo: &'a RefCell<dyn Mundo + 'a>,
    /// Mailbox root, to read the gate queue and the receipt mtime.
    pub inbox: PathBuf,
}

impl Stuck<'_> {
    fn gestion(&self) -> PathBuf {
        self.inbox
            .parent()
            .map_or_else(|| self.inbox.clone(), Path::to_path_buf)
    }

    fn inicio(&self, entry: &Value, datos: &Value, id: &str) -> Option<f64> {
        if let Some(inicio) = crate::stuck::started_of(entry, datos) {
            return Some(inicio);
        }
        // FUENTE-UNICA-R3 item 9: presence is the base row
        // (`row_ts`/`estado_fila` vote) or the legacy file; the clock
        // prefers the receipt file mtime when the file exists (the exact
        // old instant) and falls back to the row projection `ts` for a
        // receipt whose file is gone.
        let fila_ts = relay_engine_base::receipt_base::base(&self.inbox)
            .and_then(|base| relay_log::consultas::row_ts(&base, id));
        let ruta = self.inbox.join(".lanzar").join(format!("{id}.delivery"));
        if fila_ts.is_none() && !ruta.is_file() {
            return None;
        }
        std::fs::metadata(&ruta)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duracion| duracion.as_secs_f64())
            .or_else(|| fila_ts.and_then(|ts| relay_core::reloj::epoch_of(&ts).map(|e| e as f64)))
    }

    fn entrada_decision(
        &self,
        entry: &Value,
        datos: &Value,
        id: &str,
        ahora: f64,
    ) -> Option<(String, String)> {
        let estado = texto_lleno(datos, "status").unwrap_or("");
        let nombre = crate::stuck::canonical(estado)?;
        let inicio = self.inicio(entry, datos, id)?;
        let mut held = false;
        let mut live = false;
        let mut verdict = None;
        let vivo = self.mundo.borrow().sesion_viva(datos);
        match nombre {
            "encolado" => held = crate::stuck::queue_held(&self.inbox, id),
            // A `lanzado` whose dev already queued its delivery is not a
            // dead dev: the gate owns it until its verdict lands, even
            // after the session ends (GATE-RANURA-UNICA, 6 green gates lost).
            "en_gate" | "lanzado" => {
                let gestion = self.gestion();
                live = relay_engine_base::vida_lecturas::en_gate(&gestion, Some(id), None);
                if !live {
                    verdict = relay_gate::cola_io::leer(&gestion)
                        .ok()
                        .and_then(|rows| crate::stuck::gate_verdict(&rows, id));
                }
            }
            _ => {}
        }
        let decision = crate::stuck::decide(
            &crate::stuck::Input {
                state: estado,
                session_alive: vivo,
                // DEV-INTERRUMPIDO-CAIDO: the pure decision no longer reads
                // the worktree; `avanzar` checks work once for a dead
                // `lanzado` to pick the `[encargo]` notice.
                work_on_disk: false,
                queue_held: held,
                gate_live: live,
                gate_verdict: verdict,
                // VIGIA-SIN-FALSO-CAIDO: signs of life are probed below,
                // only when the sweep would otherwise take the receipt.
                recent_activity: false,
                started: Some(inicio),
                attempt_cap_s: self.mundo.borrow().tope_intento_s(
                    texto_lleno(entry, "project")
                        .or_else(|| texto_lleno(datos, "project"))
                        .unwrap_or(""),
                ),
                now: ahora,
            },
            datos,
        )?;
        // Neither a dead harness session nor the per-attempt cap buries a
        // dev that still shows signs of life (fresh commit, live
        // `entregar`, recent worktree writes): the watcher cuts without
        // warning and the session record goes stale mid-delivery, and a
        // long attempt that keeps committing is real progress. The probe
        // runs here, once per would-be sweep — never as a per-tick walk
        // over every dev.
        if nombre == "lanzado" && self.mundo.borrow().recent_activity(entry, datos) {
            None
        } else {
            Some((nombre.to_string(), decision))
        }
    }
}

impl Regla for Stuck<'_> {
    fn nombre(&self) -> &'static str {
        "stuck"
    }

    fn aplica(
        &mut self,
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
    ) -> Result<bool, Falla> {
        let id = texto_lleno(datos, "id").unwrap_or("").to_string();
        Ok(self
            .entrada_decision(entry, datos, &id, ctx.ahora)
            .is_some())
    }

    fn avanzar(
        &mut self,
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
    ) -> Result<(), Falla> {
        let id = texto_lleno(datos, "id").unwrap_or("").to_string();
        let Some((estado, motivo)) = self.entrada_decision(entry, datos, &id, ctx.ahora) else {
            return Ok(());
        };
        let ticket = ticket_de(entry, datos, &id).to_string();
        let pm = pm_de(entry, datos, ctx.po).to_string();
        // DEV-INTERRUMPIDO-CAIDO: a dead `lanzado` past the grace moves to
        // `Caido` by event (status `sin_entrega`), never to a discard. With
        // work on disk the PM gets one `[encargo]` naming the rescued path
        // and the mark silences later sweeps; with a clean tree the plain
        // `Caido` notice goes out. Both keep the worktree and branch; only
        // `target/` is freed, as in the manual discard.
        if estado == "lanzado" {
            let con_trabajo = self.mundo.borrow().trabajo_en_disco(entry, datos);
            let campo = |clave: &str| {
                texto_lleno(entry, clave)
                    .or_else(|| texto_lleno(datos, clave))
                    .unwrap_or("")
            };
            let dir = campo("directory");
            let rama = campo("branch");
            let viva = self.mundo.borrow().sesion_viva(datos);
            let liberado = if !viva && !dir.is_empty() {
                crate::recursos::liberar_target(Path::new(dir))
            } else {
                0
            };
            if con_trabajo {
                ctx.efectos.avisar(
                    &pm,
                    &ticket,
                    Some("dev-muerto"),
                    &crate::stuck::dead_dev_notice(&ticket, &id, dir, rama, ctx.inbox),
                );
                let objeto = format!("ticket:{ticket}");
                if relay_log::compromiso::objeto_valido(&objeto) {
                    if let Ok(base) = relay_log::conectar(&relay_log::ruta_db(ctx.inbox)) {
                        let cuando = relay_core::fmt_cuando(ctx.ahora as i64);
                        let synthetic_id = format!("motor-dev-muerto:{id}");
                        let facts = relay_avisos::siguiente::Hechos::default();
                        let _ = relay_avisos::compromiso::asegurar_compromiso(
                            &base,
                            &relay_avisos::compromiso::EnsureRequest {
                                holder: &pm,
                                message_id: &synthetic_id,
                                sender: "motor",
                                when: &cuando,
                                object: &objeto,
                                origin: "dev-muerto",
                                facts: &facts,
                            },
                        );
                    }
                }
                let mut campos = crate::stuck::caido_fields(&motivo);
                campos.insert("avisado_ts".into(), ctx.ahora.into());
                campos.insert("target_liberado".into(), liberado.into());
                campos.insert(
                    crate::stuck::MARCA_DEV_MUERTO.into(),
                    json!({"avisado_ts": ctx.ahora}),
                );
                *datos = ctx.proyectar(datos, json!(campos), &["espera"]);
                return Ok(());
            }
            let mut campos = crate::stuck::caido_fields(&motivo);
            campos.insert("avisado_ts".into(), ctx.ahora.into());
            campos.insert("target_liberado".into(), liberado.into());
            *datos = ctx.proyectar(datos, json!(campos), &["espera"]);
            ctx.efectos.avisar(
                &pm,
                &ticket,
                Some("stuck"),
                &crate::stuck::caido_notice(&ticket, &id, &motivo, ctx.inbox),
            );
            return Ok(());
        }
        let mut campos = crate::stuck::discard_fields(&motivo);
        // The event names the cause the sweep derived from its own reason,
        // so the per-day reader counts it without parsing text.
        campos.insert("causa".into(), json!("atascado"));
        campos.insert("avisado_ts".into(), ctx.ahora.into());
        // DESCARTE-LIBERA-TARGET: the sweep frees the same `<worktree>/target/`
        // the manual discard frees, keeping worktree and code for rescue. Only
        // without a live session (fail closed); without a worktree nothing is
        // freed and the sweep never fails.
        let viva = self.mundo.borrow().sesion_viva(datos);
        let dir = texto_lleno(entry, "directory").unwrap_or("");
        let liberado = if !viva && !dir.is_empty() {
            crate::recursos::liberar_target(Path::new(dir))
        } else {
            0
        };
        campos.insert("target_liberado".into(), liberado.into());
        *datos = ctx.proyectar(datos, json!(campos), &["espera"]);
        ctx.efectos.avisar(
            &pm,
            &ticket,
            Some("stuck"),
            &crate::stuck::notice(&ticket, &id, &estado, &motivo),
        );
        Ok(())
    }
}
