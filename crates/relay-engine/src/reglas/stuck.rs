use std::cell::RefCell;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use relay_core::entorno::Reloj as _;

use crate::avanzar::{pm_de, ticket_de, Contexto, Falla, Regla};
use relay_core::json::texto_lleno;

use crate::reglas::Mundo;

/// Rule 0: a transitory receipt past its owner-wide deadline leaves limbo
/// alone (RECIBO-ATASCADO).
///
/// `encolado` with no queue file behind it and `en_gate` with no live gate
/// row and no green verdict become `descartado` with reason
/// `atascado: <state> <timeout>` and one notice to the supervisor. A `lanzado`
/// with a dead dev moves to `Caido` by event (status `sin_entrega`) after
/// the short dead-dev grace instead of 6 h: with work on disk the supervisor gets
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

    /// Stuck clock start plus, when a real stamp knows it, the start of
    /// the attempt in course. The attempt start is the newest of the
    /// launch/retry stamps already recorded: the last `Lanzado`/
    /// `Reintentado`/`Arrancado` event (the owner reader in relay-log)
    /// and the launch/receipt stamps [`crate::stuck::started_of`] reads.
    /// A correction keeps the pedido id, so the first attempt's stamps
    /// alone would date the second attempt from the first launch
    /// (DEV-CAIDO-EN-CORRECCION). With no stamp at all the clock falls
    /// back as before (receipt file mtime, then the row projection `ts`)
    /// and the attempt start stays unknown (`None`): the caller then
    /// conserves the pedido instead of guessing which attempt a gate
    /// row belongs to. The third element is the type of that newest
    /// recorded attempt start (`Lanzado`/`Reintentado`/`Arrancado`), or
    /// `None` when the base records no start for this pedido at all:
    /// with no `Arrancado` yet there is no session of the attempt in
    /// course for a cut mark to judge (CORTE-DE-OTRO-INTENTO).
    fn inicios(
        &self,
        entry: &Value,
        datos: &Value,
        id: &str,
    ) -> Option<(f64, Option<f64>, Option<String>)> {
        let base = relay_engine_base::receipt_base::base(&self.inbox);
        let ultimo = base
            .as_ref()
            .and_then(|base| relay_log::consultas::ultimo_inicio_intento_tipo(base, id));
        let ultimo_tipo = ultimo.as_ref().map(|(_ts, tipo)| tipo.clone());
        let evento = ultimo
            .as_ref()
            .and_then(|(ts, _tipo)| relay_core::reloj::epoch_of(ts).map(|e| e as f64));
        let intento = [evento, crate::stuck::started_of(entry, datos)]
            .into_iter()
            .flatten()
            .reduce(f64::max);
        if let Some(inicio_intento) = intento {
            return Some((inicio_intento, Some(inicio_intento), ultimo_tipo));
        }
        // FUENTE-UNICA-R3 item 9: presence is the base row
        // (`row_ts`/`estado_fila` vote) or the legacy file; the clock
        // prefers the receipt file mtime when the file exists (the exact
        // old instant) and falls back to the row projection `ts` for a
        // receipt whose file is gone.
        let fila_ts = base.and_then(|base| relay_log::consultas::row_ts(&base, id));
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
            .map(|inicio| (inicio, None, ultimo_tipo))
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
        let (inicio, intento_desde, ultimo_tipo) = self.inicios(entry, datos, id)?;
        let mut held = false;
        let mut live = false;
        let mut verdict = None;
        let vivo = self.mundo.borrow().sesion_viva(datos);
        match nombre {
            "encolado" => held = crate::stuck::queue_held(&self.inbox, id),
            // A `lanzado` whose dev already queued its delivery is not a
            // dead dev: the gate owns it until its verdict lands, even
            // after the session ends (GATE-RANURA-UNICA, 6 green gates lost).
            // A `lanzado` in a correction counts only rows queued since
            // the attempt in course started: the previous attempt's
            // verdict belongs to that attempt, not to this dev
            // (DEV-CAIDO-EN-CORRECCION). An `en_gate` keeps counting
            // every row, as before.
            "en_gate" | "lanzado" => {
                let gestion = self.gestion();
                live = relay_engine_base::vida_lecturas::en_gate(&gestion, Some(id), None);
                if !live {
                    verdict = relay_gate::cola_io::leer(&gestion).ok().and_then(|rows| {
                        if nombre == "lanzado" {
                            crate::stuck::gate_verdict_desde(&rows, id, intento_desde)
                        } else {
                            crate::stuck::gate_verdict(&rows, id)
                        }
                    });
                }
            }
            _ => {}
        }
        // DEV-CAIDO-SE-REANUDA: the watcher's once-per-session cut mark
        // (`relay_engine_base::lanzador::tick::corte_de`, the owner of
        // `.reanudados`) — a refused resume, or an accepted one past its
        // margin, makes a dead marked session `Caido` in this same pass;
        // an accepted resume still inside its margin keeps the receipt
        // (the queued message has not made the session busy yet).
        // CORTE-DE-OTRO-INTENTO: the mark belongs to the session the
        // attempt that opened it started. When the newest recorded
        // attempt start is `Reintentado`/`Lanzado` (no `Arrancado` yet)
        // the attempt in course has opened no session, so the mark —
        // still naming the previous attempt's session in the receipt —
        // is ignored and the normal grace from that start rules. With
        // no recorded start at all the mark counts as before; with
        // `Arrancado` last, a spent mark still drops it at once.
        let sesion = texto_lleno(datos, "session")
            .or_else(|| texto_lleno(entry, "session"))
            .unwrap_or("");
        let corte = relay_engine_base::lanzador::tick::corte_de(&self.inbox, sesion, ahora);
        let corte_de_otro_intento =
            matches!(ultimo_tipo.as_deref(), Some("Reintentado" | "Lanzado"));
        let ya_reanudada = !corte_de_otro_intento
            && matches!(
                corte,
                relay_engine_base::lanzador::tick::Corte::Rechazada
                    | relay_engine_base::lanzador::tick::Corte::AceptadaExpirada
            );
        let corte_en_margen = !corte_de_otro_intento
            && corte == relay_engine_base::lanzador::tick::Corte::AceptadaEnMargen;
        // A spent cut skips recent writes and a recent commit, never live
        // work: a resumed session in the shared service has no process of
        // its own, so a delivery in flight or live work under its
        // worktree is probed here, once, for a marked dead `lanzado`.
        let trabajo_vivo = nombre == "lanzado"
            && ya_reanudada
            && !vivo
            && self.mundo.borrow().trabajo_vivo(entry, datos);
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
                sesion_ya_reanudada: ya_reanudada,
                corte_en_margen,
                trabajo_vivo,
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
        // A spent cut resume (DEV-CAIDO-SE-REANUDA) skips this veto too:
        // the cut's own recent writes are not a live dev.
        if nombre == "lanzado"
            && !(ya_reanudada && !vivo)
            && self.mundo.borrow().recent_activity(entry, datos)
        {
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
        // work on disk the supervisor gets one `[encargo]` naming the rescued path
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
            let dir = campo("directory").to_string();
            let rama = campo("branch").to_string();
            let viva = self.mundo.borrow().sesion_viva(datos);
            let liberado = if !viva && !dir.is_empty() {
                crate::recursos::liberar_target(Path::new(&dir))
            } else {
                0
            };
            // The motor relaunching alone: a death with a closed cause
            // (`sin-sesion`/`sin-avance`) and retries left is relaunched
            // `--retry` from its branch tip by the same CLI a person runs,
            // and nobody is told. The counter is read before this death is
            // projected `Caido`, so it counts only prior deaths. Without a
            // recorded prompt or project there is no relaunch to fire —
            // `encolar` rejects a launch with no `--repo` under launchd's
            // cwd `/` — and the legacy notice path below stands.
            let causa = crate::stuck::causa_muerte(entry, datos);
            let previos = self.mundo.borrow().reintentos_auto(&ticket, causa);
            let prompt = campo("prompt").to_string();
            let project = campo("project").to_string();
            let harness = campo("harness").to_string();
            let modelo = campo("modelo").to_string();
            let relanzamiento = crate::stuck::Relanzamiento {
                prompt: &prompt,
                project: &project,
                harness: &harness,
                modelo: &modelo,
            };
            let mut campos = crate::stuck::caido_fields(&motivo);
            campos.insert("causa".into(), json!(causa));
            campos.insert("avisado_ts".into(), ctx.ahora.into());
            campos.insert("target_liberado".into(), liberado.into());
            if con_trabajo {
                campos.insert(
                    crate::stuck::MARCA_DEV_MUERTO.into(),
                    json!({"avisado_ts": ctx.ahora}),
                );
            }
            *datos = ctx.proyectar(datos, json!(campos), &["espera"]);
            if previos < crate::stuck::TOPE_REINTENTOS_AUTO {
                if !prompt.is_empty() && !project.is_empty() {
                    // `--retry` without a SHA resumes at the previous
                    // attempt's tip on its branch (encolar's own rule).
                    // `--repo`/`--modelo`/`--harness` ride along from the
                    // dead attempt's own fields: under launchd (cwd `/`)
                    // an enqueue without `--repo` is rejected a priori,
                    // and a `--modelo` born launch would come back on
                    // `[roles.dev]` instead of its model.
                    let argv =
                        crate::stuck::argv_reintento(ctx.inbox, &ticket, causa, relanzamiento);
                    let args: Vec<&str> = argv.iter().map(String::as_str).collect();
                    if self.mundo.borrow_mut().relay(&args).is_ok() {
                        return Ok(());
                    }
                    // The relaunch refused: fall through to the notice, so
                    // a death never vanishes silently.
                }
            } else {
                // The third death with this cause needs judgment: one
                // escalation to the PO (compromiso, once per pedido) naming
                // the command, and the `Escalated` fact in the store.
                let po = ctx.po.to_string();
                let objeto = format!("ticket:{ticket}");
                let mut avisar = false;
                let mut asegurado = false;
                if relay_log::compromiso::objeto_valido(&objeto) {
                    if let Ok(mut base) = relay_log::conectar(&relay_log::ruta_db(ctx.inbox)) {
                        let cuando = relay_core::fmt_cuando(ctx.ahora as i64);
                        let synthetic_id = format!("motor-reintento-agotado:{id}");
                        let facts = relay_avisos::siguiente::Hechos::default();
                        // Para arriba, not a plain ensure: the ticket row
                        // is already open for the (dead) dev since the
                        // launch (`encolar`), and `Caido` does not close
                        // it, so a plain ensure would merge with
                        // `is_new = false` and nobody would be told.
                        //
                        // The notice is decided by THIS pedido's
                        // `Escalated` fact, not by `is_new`: the ladder
                        // may already have climbed the ticket row onto
                        // the PO (the 30 min rung), where re-ensuring
                        // merges with `is_new = false` — yet this death
                        // is still the escalation nobody has been told
                        // about. A pedido the store already shows
                        // escalated says nothing twice.
                        let ya_escalado = relay_log::consultas::escaladas(&base)
                            .iter()
                            .any(|e| e.pedido == id);
                        if relay_avisos::compromiso::asegurar_para_arriba(
                            &base,
                            &relay_avisos::compromiso::EnsureRequest {
                                holder: &po,
                                message_id: &synthetic_id,
                                sender: "motor",
                                when: &cuando,
                                object: &objeto,
                                origin: "reintento-agotado",
                                facts: &facts,
                            },
                            &po,
                        )
                        .is_ok()
                        {
                            asegurado = true;
                            avisar = !ya_escalado;
                        }
                        if !ya_escalado {
                            if let Ok(pedido) = relay_core::ids::PedidoId::nuevo(&id) {
                                if let Ok(actor) = relay_core::evento::Actor::nuevo("motor") {
                                    let evento = relay_core::evento::Evento::Escalated {
                                        pedido,
                                        class:
                                            relay_core::estado::EscalationClass::UnclassifiedFailure,
                                        detail: format!(
                                            "{causa}: {} automatic retries without delivery",
                                            crate::stuck::TOPE_REINTENTOS_AUTO
                                        ),
                                        actor,
                                        en: relay_core::entorno::Sistema.ahora(),
                                    };
                                    let _ = relay_log::registrar(
                                        &mut base,
                                        &evento,
                                        relay_log::Origen::numerado(format!(
                                            "motor-reintento/{id}"
                                        )),
                                        None,
                                    );
                                }
                            }
                        }
                    }
                }
                if avisar {
                    ctx.efectos.avisar(
                        &po,
                        &ticket,
                        Some("reintento-agotado"),
                        &crate::stuck::mensaje_escalamiento(
                            &ticket,
                            &id,
                            causa,
                            ctx.inbox,
                            relanzamiento,
                        ),
                    );
                }
                if asegurado {
                    return Ok(());
                }
                // The escalation could not be recorded: fall through to
                // the legacy notice so the death is never silent.
            }
            if con_trabajo {
                ctx.efectos.avisar(
                    &pm,
                    &ticket,
                    Some("dev-muerto"),
                    &crate::stuck::dead_dev_notice(&ticket, &id, &dir, &rama, ctx.inbox),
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
                return Ok(());
            }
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
            &crate::stuck::notice(&ticket, &id, &estado, &motivo, ctx.inbox),
        );
        Ok(())
    }
}
