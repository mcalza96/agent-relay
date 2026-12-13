use std::cell::RefCell;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::avanzar::{pm_de, texto, ticket_de, Contexto, Falla, Regla};

use super::Mundo;

/// Rule 0: a transitory receipt past its owner-wide deadline leaves limbo
/// alone (RECIBO-ATASCADO).
///
/// `encolado` with no queue file behind it, `lanzado` with no live dev and
/// `en_gate` with no live gate row and no green verdict become `descartado`
/// with reason `atascado: <state> <timeout>` and one notice to the PM. The
/// row keeps deriving from receipts, so dependents unblock with no human.
/// Legitimate waits keep their receipt: a queued request (quota or
/// dependency), a live dev, a live gate row, or a green gate awaiting
/// register/signature. A `lanzado` with a dead dev is swept after the
/// short dead-dev grace instead of 6 h — unless its worktree holds work
/// on disk, which keeps the receipt with one `[encargo]` to the PM
/// (DEV-MUERTO-PRONTO).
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
        let fila_ts = crate::receipt_base::base(&self.inbox)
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
        let estado = texto(datos, "status").unwrap_or("");
        let nombre = crate::stuck::canonical(estado)?;
        let inicio = self.inicio(entry, datos, id)?;
        let mut held = false;
        let mut live = false;
        let mut verdict = None;
        let mut work = false;
        let vivo = self.mundo.borrow().sesion_viva(datos);
        match nombre {
            "encolado" => held = crate::stuck::queue_held(&self.inbox, id),
            "lanzado" => {
                // DEV-MUERTO-PRONTO: the work check (git) only runs for a
                // dead dev already past the grace; anything else decides
                // without it.
                if !vivo && ahora - inicio > crate::stuck::DEAD_DEV_GRACE_S {
                    work = self.mundo.borrow().trabajo_en_disco(entry, datos);
                }
            }
            "en_gate" => {
                let gestion = self.gestion();
                live = crate::vida_lecturas::en_gate(&gestion, Some(id), None);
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
                work_on_disk: work,
                queue_held: held,
                gate_live: live,
                gate_verdict: verdict,
                started: Some(inicio),
                now: ahora,
            },
            datos,
        )?;
        Some((nombre.to_string(), decision))
    }

    /// DEV-MUERTO-PRONTO: a `lanzado` past the dead-dev grace whose dev is
    /// gone but whose worktree holds work on disk. Not discarded: the PM
    /// gets one `[encargo]` to rescue it, and the mark on the receipt
    /// keeps later sweeps silent. Cheap facts first; the git-backed work
    /// check runs last.
    fn dev_muerto_con_trabajo(&self, entry: &Value, datos: &Value, id: &str, ahora: f64) -> bool {
        if crate::stuck::already_swept(datos) {
            return false;
        }
        if datos
            .get(crate::stuck::MARCA_DEV_MUERTO)
            .is_some_and(|m| !m.is_null())
        {
            return false;
        }
        if texto(datos, "status").and_then(crate::stuck::canonical) != Some("lanzado") {
            return false;
        }
        if self.mundo.borrow().sesion_viva(datos) {
            return false;
        }
        let Some(inicio) = self.inicio(entry, datos, id) else {
            return false;
        };
        if ahora - inicio <= crate::stuck::DEAD_DEV_GRACE_S {
            return false;
        }
        self.mundo.borrow().trabajo_en_disco(entry, datos)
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
        let id = texto(datos, "id").unwrap_or("").to_string();
        Ok(self
            .entrada_decision(entry, datos, &id, ctx.ahora)
            .is_some()
            || self.dev_muerto_con_trabajo(entry, datos, &id, ctx.ahora))
    }

    fn avanzar(
        &mut self,
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
    ) -> Result<(), Falla> {
        let id = texto(datos, "id").unwrap_or("").to_string();
        // DEV-MUERTO-PRONTO: dead dev with work on disk keeps its receipt;
        // the PM gets one `[encargo]` (object `ticket:<ticket>`, ensured
        // through the single commitment point) and the mark silences
        // later sweeps.
        if self.dev_muerto_con_trabajo(entry, datos, &id, ctx.ahora) {
            let ticket = ticket_de(entry, datos, &id).to_string();
            let pm = pm_de(entry, datos, ctx.po).to_string();
            ctx.efectos.avisar(
                &pm,
                &ticket,
                Some("dev-muerto"),
                &crate::stuck::dead_dev_notice(&ticket, &id),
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
            *datos = ctx.proyectar(
                datos,
                json!({crate::stuck::MARCA_DEV_MUERTO: {"avisado_ts": ctx.ahora}}),
                &[],
            );
            return Ok(());
        }
        let Some((estado, motivo)) = self.entrada_decision(entry, datos, &id, ctx.ahora) else {
            return Ok(());
        };
        let ticket = ticket_de(entry, datos, &id).to_string();
        let pm = pm_de(entry, datos, ctx.po).to_string();
        let mut campos = crate::stuck::discard_fields(&motivo);
        campos.insert("avisado_ts".into(), ctx.ahora.into());
        // DESCARTE-LIBERA-TARGET: the sweep frees the same `<worktree>/target/`
        // the manual discard frees, keeping worktree and code for rescue. Only
        // without a live session (fail closed); without a worktree nothing is
        // freed and the sweep never fails.
        let viva = self.mundo.borrow().sesion_viva(datos);
        let dir = texto(entry, "directory").unwrap_or("");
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
