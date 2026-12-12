#![forbid(unsafe_code)]
//! RUST-65 C: the three motor rules (`integrar`, `registrar`, `resume`), port
//! of `worktree/engine_{integrate,register,resume}.py`. Every outside read or
//! write goes through [`Mundo`], so the decisions are testable with doubles.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use relay_core::json::texto;

use crate::avanzar::{pm_de, ticket_de, Contexto, Falla, Regla, FINAL};

/// Outside world of the rules: child commands, git, the forge and files.
pub trait Mundo {
    /// Runs `relay <args>`; `Err` carries the rejection text.
    fn relay(&mut self, args: &[&str]) -> Result<String, Falla>;
    /// Is the request's session still alive?
    fn sesion_viva(&self, datos: &Value) -> bool;
    /// `detenido_min` of the project, in seconds.
    fn tope_detenido_s(&self, proyecto: &str) -> f64;
    /// `gate_tope_s` of the project.
    fn tope_gate_s(&self, proyecto: &str) -> f64;
    /// The line record (`.lineas/<name>.json`), if any.
    fn linea(&self, nombre: &str) -> Option<Value>;
    /// Does `directorio` exist?
    fn existe(&self, directorio: &str) -> bool;
    /// STATUS cell state of the request's ticket (`returned`, `closed`, …).
    fn estado_fila(&self, entry: &Value) -> Option<String>;
    /// Raw `(comments, commits)` of the PR (`repos/{nombre}/issues/{n}/comments`,
    /// `repos/{nombre}/pulls/{n}/commits`); a rate limit is a transient wait.
    fn conversacion(&self, proyecto: &str, nombre: &str, pr: u64) -> Result<(Value, Value), Falla>;
    /// Is the PR open and unmerged? `None` when the forge cannot tell.
    /// Answered from the single per-tick listing, never with a GET per PR.
    fn pr_abierta(&self, proyecto: &str, pr: u64) -> Option<bool>;
    /// Open PR numbers of the project, from the single per-tick listing
    /// (one forge call per project per tick). `None` when the forge
    /// cannot tell: callers fail closed.
    fn prs_abiertas(&self, proyecto: &str) -> Option<std::collections::BTreeSet<u64>> {
        let _ = proyecto;
        None
    }
    /// Head of the open PR (what the motor registers, never the receipt commit).
    fn head_real(&self, proyecto: &str, pr: u64) -> Result<String, Falla>;
    /// Rows of `.sesiones/aprobaciones.jsonl`.
    fn firmas(&self) -> Vec<Value>;
    /// Rows of the project's gate book (the recorded gate events); `None` when unreadable.
    fn filas_gate(&self, proyecto: &str) -> Option<Vec<Value>>;
    /// Tree the merge of `head` with today's main would give.
    fn arbol_de_main(&self, proyecto: &str, head: &str) -> Option<String>;
    /// Pushes and opens (or reuses) the PR of a line or a request: `(pr, sha)`.
    fn asegurar(
        &mut self,
        nombre: &str,
        recibos: &[(String, Value)],
    ) -> Result<(u64, String), Falla>;
    /// Comments on the PR.
    fn comentar(&mut self, proyecto: &str, pr: u64, texto: &str) -> Result<(), Falla>;
    /// Closes the PR with a comment.
    fn cerrar_pr(&mut self, proyecto: &str, pr: u64, comentario: &str) -> Result<(), String>;
    /// Quiet-PR tope of the project, in seconds (PR-QUIETA).
    fn tope_quieta_s(&self, proyecto: &str) -> f64 {
        let _ = proyecto;
        crate::pr_quieta::tope_s(crate::pr_quieta::DEFAULT_QUIETA_MIN)
    }
    /// The gate judged `head` of the PR red (a gate event row).
    fn gate_rojo(&self, proyecto: &str, pr: u64, head: &str) -> bool {
        let _ = (proyecto, pr, head);
        false
    }
    /// The gate judged `head` of the PR green (a gate event row).
    fn gate_verde(&self, proyecto: &str, pr: u64, head: &str) -> bool {
        let _ = (proyecto, pr, head);
        false
    }
    /// A role signature covers `head` of the PR.
    fn firmado_pr(&self, pr: u64, head: &str) -> bool {
        let _ = (pr, head);
        false
    }
    /// Merging `head` into `origin/main` changes nothing. `None` when git
    /// cannot tell: the caller fails closed.
    fn diff_vacio(&self, proyecto: &str, head: &str) -> Option<bool> {
        let _ = (proyecto, head);
        None
    }
    /// Re-runs the delivery early rules (`delivery.reglas`) over `head`:
    /// the presign on `base...head` plus the project's `gate_reglas` under
    /// `reglas_entrega_s`. `Ok(Pasa)` is green, `Ok(Expiro)` exceeded the
    /// tope again, `Err` is the red detail. Doubles decide (default refuses).
    fn reglas_entrega(
        &mut self,
        proyecto: &str,
        base: &str,
        head: &str,
        dir: &str,
    ) -> Result<RevisionReglas, String> {
        let _ = (proyecto, base, head, dir);
        Err("mundo sin reglas de entrega".to_string())
    }
    /// Enqueues the delivery gate of the request (the same row `entregar`
    /// queues: tipo `entrega`, etapa `entrega`, the line branch or main as
    /// its base) and wakes the gate worker. Returns the queue row id.
    /// Doubles decide (default refuses).
    fn encolar_gate(
        &mut self,
        inbox: &Path,
        entry: &Value,
        datos: &Value,
    ) -> Result<String, String> {
        let _ = (inbox, entry, datos);
        Err("mundo sin cola de gate".to_string())
    }
    /// The granted authorization of type `tipo` over `head`, if any
    /// (DELIVER-NATIVE-UNBLOCK C4): the `candados-ok` stamp in force comes
    /// from `merge_encolar::candados_ok_vigente`; anything else is fail
    /// closed. Doubles decide (default: nothing granted).
    fn autorizacion_concedida(
        &mut self,
        inbox: &Path,
        tipo: &str,
        head: &str,
        pr: Option<u64>,
    ) -> Option<String> {
        let _ = (inbox, tipo, head, pr);
        None
    }
}

/// Statuses whose request no longer lives.
fn final_(datos: &Value) -> bool {
    texto(datos, "status")
        .filter(|s| !s.is_empty())
        .is_some_and(|s| FINAL.contains(&relay_log::consultas::normalizar(s)))
}

fn entero(datos: &Value, clave: &str) -> Option<u64> {
    datos.get(clave).and_then(Value::as_u64).filter(|n| *n > 0)
}

fn verdadero(datos: &Value, clave: &str) -> bool {
    match datos.get(clave) {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// Live requests of `linea` not yet integrated.
fn pendientes(recibos: &[(String, Value)], linea: &str) -> Vec<String> {
    recibos
        .iter()
        .filter(|(_, d)| {
            texto(d, "linea").filter(|s| !s.is_empty()) == Some(linea)
                && !final_(d)
                && !verdadero(d, "linea_integrada")
        })
        .map(|(id, _)| id.clone())
        .collect()
}

/// The PR that freezes a line: the lowest one among its live requests.
fn pr_de_linea(recibos: &[(String, Value)], linea: &str) -> Option<u64> {
    recibos
        .iter()
        .filter(|(_, d)| texto(d, "linea").filter(|s| !s.is_empty()) == Some(linea) && !final_(d))
        .filter_map(|(_, d)| entero(d, "pr"))
        .min()
}

/// Line rejections the motor waits out instead of handing to the PM.
const PASAJERAS: [&str; 3] = [
    "está congelada por el PR",
    "no está observada como terminada/idle",
    "llegó al tope de",
];

// ---------------------------------------------------------------- integrar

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
        let Some(nombre) = texto(entry, "linea").filter(|s| !s.is_empty()) else {
            return Ok(false);
        };
        if texto(datos, "status").filter(|s| !s.is_empty()) != Some("delivered")
            || verdadero(datos, "linea_integrada")
        {
            return Ok(false);
        }
        // Without a record there is nothing to check: `integrate` says the line is gone.
        if let Some(ln) = self.mundo.borrow().linea(nombre) {
            let viva = !matches!(
                relay_log::consultas::normalizar(
                    texto(&ln, "status").filter(|s| !s.is_empty()).unwrap_or("")
                ),
                "closed" | "discarded"
            ) && texto(&ln, "directory")
                .filter(|s| !s.is_empty())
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
        let id = texto(datos, "id")
            .filter(|s| !s.is_empty())
            .unwrap_or("")
            .to_string();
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
                    de: json!(texto(datos, "linea").filter(|s| !s.is_empty())),
                    motivo,
                })
            }
            Err(otra) => Err(otra),
        }
    }
}

// ---------------------------------------------------------------- resume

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

fn salidas(inbox: &Path, entry: &Value, pid: &str, ticket: &str, motivo: &str) -> String {
    let pm = texto(entry, "pm").filter(|s| !s.is_empty()).unwrap_or("");
    format!(
        "relanza con `relay inbox lanzar {i} --pm {pm} --ticket {ticket} --retry --causa CAUSA` \
         o descarta con `relay dev_worktree descartar {i} --pedido {pid} --causa CAUSA` \
         (CAUSA de la lista cerrada: rojo-dev|alcance-partido|bug-flujo|choque-pr|premisa-falsa; \
         contexto: {motivo})",
        i = inbox.display()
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
        if texto(datos, "status").filter(|s| !s.is_empty()) != Some("lanzado") && !propia {
            return Ok(false);
        }
        let proyecto = texto(entry, "project")
            .filter(|s| !s.is_empty())
            .or_else(|| texto(datos, "project").filter(|s| !s.is_empty()))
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
        let datos_min = json!({
            "status": datos.get("status"), "commit": datos.get("commit"),
            "resume_enviado": datos.get("resume_enviado"), "espera": datos.get("espera"),
        });
        self.decision = crate::reacciones::resume(&crate::reacciones::Entrada {
            datos: &datos_min,
            de,
            // The launcher records the session in the launch record; the
            // receipt may not carry it.
            vivo: self
                .mundo
                .borrow()
                .sesion_viva(&json!({ "session": sesion })),
            inicio,
            ahora: ctx.ahora,
            tope_s: self.mundo.borrow().tope_detenido_s(proyecto),
        });
        Ok(self.decision.is_some())
    }

    fn avanzar(
        &mut self,
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
    ) -> Result<(), Falla> {
        let id = texto(datos, "id")
            .filter(|s| !s.is_empty())
            .unwrap_or("")
            .to_string();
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
                    ctx.efectos
                        .avisar(&pm, &ticket, Some("resume:sin-causa"), &texto);
                }
            }
            None => {}
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- stuck

/// Rule 0: a transitory receipt past its owner-wide deadline leaves limbo
/// alone (RECIBO-ATASCADO).
///
/// `encolado` with no queue file behind it, `lanzado` with no live dev and
/// `en_gate` with no live gate row and no green verdict become `descartado`
/// with reason `atascado: <state> <timeout>` and one notice to the PM. The
/// row keeps deriving from receipts, so dependents unblock with no human.
/// Legitimate waits keep their receipt: a queued request (quota or
/// dependency), a live dev, a live gate row, or a green gate awaiting
/// register/signature.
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
        let estado = texto(datos, "status")
            .filter(|s| !s.is_empty())
            .unwrap_or("");
        let nombre = crate::stuck::canonical(estado)?;
        let inicio = self.inicio(entry, datos, id)?;
        let mut held = false;
        let mut live = false;
        let mut verdict = None;
        match nombre {
            "encolado" => held = crate::stuck::queue_held(&self.inbox, id),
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
                session_alive: self.mundo.borrow().sesion_viva(datos),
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
        let id = texto(datos, "id")
            .filter(|s| !s.is_empty())
            .unwrap_or("")
            .to_string();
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
        let id = texto(datos, "id")
            .filter(|s| !s.is_empty())
            .unwrap_or("")
            .to_string();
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
        let dir = texto(entry, "directory")
            .filter(|s| !s.is_empty())
            .unwrap_or("");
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

// ---------------------------------------------------------------- pr quieta

/// Rule 6: an open PR of a delivered request with no new fact past the
/// quiet tope gets one `[encargo]` to its owner naming the step
/// (PR-QUIETA).
///
/// The step comes from facts: a red gate (the PM reworks/relaunches), a
/// requested signature nobody gave (the PO signs), a green gate plus the
/// signature with no merge queued (the PM follows the merge up). The watch
/// mark (`pr_quieta`) records `(pr, head, paso, desde)`: the same head and
/// step past the tope notifies once, and any new fact (head, gate row,
/// signature, `--objeto` message) changes the step or the head and drops
/// the mark silently — a fact closes it, never a timeout. Closed receipts
/// with an empty diff never reach this rule (the pass skips final
/// receipts); the motor sweep in `motor_real` retires their PR instead.
///
/// Cost: one open-PR listing per project per tick (shared with the sweep
/// through the world's memo), the decision inputs computed once per
/// receipt in `aplica` and reused in `avanzar`.
pub struct PrQuieta<'a> {
    pub mundo: &'a RefCell<dyn Mundo + 'a>,
    /// `aplica` runs right before `avanzar` for the same receipt: the
    /// decision computed once is reused, never recomputed.
    vista: Option<(String, Option<VistaQuieta>)>,
    /// Open-PR sets already listed this pass, one entry per project.
    conjuntos: BTreeMap<String, Option<BTreeSet<u64>>>,
}

/// The quiet-PR decision of one receipt: the step, its owner and where.
#[derive(Debug, Clone)]
struct VistaQuieta {
    proyecto: String,
    paso: crate::pr_quieta::Paso,
    dueno: crate::pr_quieta::Dueno,
}

impl<'a> PrQuieta<'a> {
    /// A quiet-PR rule over `mundo`.
    pub fn new(mundo: &'a RefCell<dyn Mundo + 'a>) -> Self {
        Self {
            mundo,
            vista: None,
            conjuntos: BTreeMap::new(),
        }
    }
}

impl PrQuieta<'_> {
    fn proyecto<'v>(entry: &'v Value, datos: &'v Value) -> &'v str {
        texto(entry, "project")
            .filter(|s| !s.is_empty())
            .or_else(|| texto(datos, "project").filter(|s| !s.is_empty()))
            .unwrap_or("")
    }

    /// The merge is already queued: the rule watches nothing.
    fn merge_encolado(datos: &Value) -> bool {
        verdadero(datos, "merge_queued")
            || verdadero(datos, "merge_encolado")
            || datos.get("merge").is_some_and(|m| !m.is_null())
    }

    /// The open-PR set of the project, listed once per pass: every
    /// `pr_abierta` answer of this rule comes from this set.
    fn abiertas(&mut self, proyecto: &str) -> Option<BTreeSet<u64>> {
        if let Some(v) = self.conjuntos.get(proyecto) {
            return v.clone();
        }
        let v = self.mundo.borrow().prs_abiertas(proyecto);
        self.conjuntos.insert(proyecto.to_string(), v.clone());
        v
    }

    /// The quiet-PR decision of one receipt, computed once and memoized
    /// for the `avanzar` right after. `pr_abierta` comes from the single
    /// per-project listing, never from a GET per PR.
    fn decision(&mut self, entry: &Value, datos: &Value, id: &str) -> Option<VistaQuieta> {
        if let Some((guardado, vista)) = self.vista.as_ref() {
            if guardado == id {
                return vista.clone();
            }
        }
        let vista = self.decision_fria(entry, datos);
        self.vista = Some((id.to_string(), vista.clone()));
        vista
    }

    fn decision_fria(&mut self, entry: &Value, datos: &Value) -> Option<VistaQuieta> {
        let pr = entero(datos, "pr")?;
        let head = texto(datos, "pr_head")
            .filter(|s| !s.is_empty())?
            .to_string();
        let proyecto = Self::proyecto(entry, datos).to_string();
        if !self.abiertas(&proyecto)?.contains(&pr) {
            return None;
        }
        let e = crate::pr_quieta::Entrada {
            pr_abierta: true,
            gate_rojo: datos.get("rojo").is_some()
                || self.mundo.borrow().gate_rojo(&proyecto, pr, &head),
            gate_verde: self.mundo.borrow().gate_verde(&proyecto, pr, &head),
            firma_pedida: true,
            firmada: self.mundo.borrow().firmado_pr(pr, &head),
            merge_encolado: Self::merge_encolado(datos),
            diff_vacio: false,
            recibo_cerrado: false,
        };
        let (paso, dueno) = crate::pr_quieta::decidir(&e)?;
        Some(VistaQuieta {
            proyecto,
            paso,
            dueno,
        })
    }
}

impl Regla for PrQuieta<'_> {
    fn nombre(&self) -> &'static str {
        "pr_quieta"
    }

    fn aplica(
        &mut self,
        _ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
    ) -> Result<bool, Falla> {
        if !matches!(
            texto(datos, "status").filter(|s| !s.is_empty()),
            Some("delivered" | "verified")
        ) {
            return Ok(false);
        }
        if texto(datos, "pr_head").filter(|s| !s.is_empty()).is_none()
            || entero(datos, "pr").is_none()
        {
            return Ok(false);
        }
        let id = texto(datos, "id")
            .filter(|s| !s.is_empty())
            .unwrap_or("")
            .to_string();
        if self.decision(entry, datos, &id).is_some() {
            return Ok(true);
        }
        Ok(datos.get(crate::pr_quieta::MARCA_QUIETA).is_some())
    }

    fn avanzar(
        &mut self,
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
    ) -> Result<(), Falla> {
        let id = texto(datos, "id")
            .filter(|s| !s.is_empty())
            .unwrap_or("")
            .to_string();
        let pr = entero(datos, "pr").unwrap_or(0);
        let head = texto(datos, "pr_head")
            .filter(|s| !s.is_empty())
            .unwrap_or("")
            .to_string();
        let Some(v) = self.decision(entry, datos, &id) else {
            if datos.get(crate::pr_quieta::MARCA_QUIETA).is_some() {
                *datos = ctx.proyectar(datos, json!({}), &[crate::pr_quieta::MARCA_QUIETA]);
            }
            return Ok(());
        };
        let (paso, dueno) = (v.paso, v.dueno);
        let marca = datos
            .get(crate::pr_quieta::MARCA_QUIETA)
            .cloned()
            .unwrap_or(Value::Null);
        if crate::pr_quieta::misma_marca(&marca, pr, &head, paso) {
            let tope = self.mundo.borrow().tope_quieta_s(&v.proyecto);
            if crate::pr_quieta::vencida(&marca, ctx.ahora, tope) {
                let ticket = ticket_de(entry, datos, &id).to_string();
                let buzon = match dueno {
                    crate::pr_quieta::Dueno::Pm => pm_de(entry, datos, ctx.po).to_string(),
                    crate::pr_quieta::Dueno::Po => ctx.po.to_string(),
                };
                // COMPROMISO C4: `siguiente` words the notice from the
                // quiet step fact (no per-rule text), and the rule
                // ensures the PR commitment the pass later pushes.
                let objeto = format!("pr:{pr}@{head}");
                let facts = relay_avisos::siguiente::Hechos {
                    quiet_pr: Some(relay_avisos::siguiente::QuietPr {
                        pr,
                        head: head.clone(),
                        ticket: ticket.clone(),
                        request_id: id.clone(),
                        step: paso.clave().to_string(),
                        quiet_minutes: tope / 60.0,
                    }),
                    ..Default::default()
                };
                let accion = relay_avisos::siguiente::siguiente(Some(&objeto), &facts);
                let cuando = relay_core::fmt_cuando(ctx.ahora as i64);
                let sintetica = relay_avisos::siguiente::fila_sintetica(
                    &buzon,
                    "motor",
                    &cuando,
                    Some(&objeto),
                );
                let texto_aviso = relay_avisos::siguiente::texto(
                    &accion,
                    &sintetica,
                    &ctx.inbox.to_string_lossy(),
                    ctx.po,
                );
                ctx.efectos
                    .avisar(&buzon, &ticket, Some("pr-quieta"), &texto_aviso);
                if let Ok(base) = relay_log::conectar(&relay_log::ruta_db(ctx.inbox)) {
                    let synthetic_id = format!("{id}:pr{pr}@{head}");
                    let _ = relay_avisos::compromiso::asegurar_compromiso(
                        &base,
                        &relay_avisos::compromiso::EnsureRequest {
                            holder: &buzon,
                            message_id: &synthetic_id,
                            sender: "motor",
                            when: &cuando,
                            object: &objeto,
                            origin: "pr-quieta",
                            facts: &facts,
                        },
                    );
                }
                let mut aviso = marca.clone();
                if let Some(m) = aviso.as_object_mut() {
                    m.insert("avisado".into(), json!(true));
                    m.insert("avisado_ts".into(), json!(ctx.ahora));
                }
                *datos = ctx.proyectar(datos, json!({crate::pr_quieta::MARCA_QUIETA: aviso}), &[]);
            }
            return Ok(());
        }
        *datos = ctx.proyectar(
            datos,
            json!({crate::pr_quieta::MARCA_QUIETA: crate::pr_quieta::marca_nueva(pr, &head, paso, ctx.ahora)}),
            &[],
        );
        Ok(())
    }
}

impl PrQuieta<'_> {
    /// Retires the PRs of `closed` receipts whose diff against main is
    /// empty (the pass skips final receipts, so the rule above never sees
    /// them): the forge close plus one notice per PR; a failed close is
    /// reported and retried next tick, a forge-closed PR needs nothing.
    /// One open-PR listing per project per tick: receipts are grouped
    /// first, the forge is never asked per receipt. Returns one motor-log
    /// line per closed PR.
    pub fn barrer(
        recibos: &[(String, Value)],
        mundo: &RefCell<dyn Mundo + '_>,
        po: &str,
        avisos: &mut Vec<(String, String, String)>,
    ) -> Vec<String> {
        let mut por_proyecto: BTreeMap<String, Vec<&(String, Value)>> = BTreeMap::new();
        for recibo in recibos {
            let datos = &recibo.1;
            if texto(datos, "status").filter(|s| !s.is_empty()) != Some("closed") {
                continue;
            }
            let (Some(pr), Some(head)) = (
                entero(datos, "pr"),
                texto(datos, "pr_head").filter(|s| !s.is_empty()),
            ) else {
                continue;
            };
            if pr == 0 || head.is_empty() {
                continue;
            }
            let proyecto = texto(datos, "project")
                .filter(|s| !s.is_empty())
                .unwrap_or("");
            if proyecto.is_empty() {
                continue;
            }
            por_proyecto
                .entry(proyecto.to_string())
                .or_default()
                .push(recibo);
        }
        let mut salidas = Vec::new();
        for (proyecto, grupo) in &por_proyecto {
            let Some(abiertas) = mundo.borrow().prs_abiertas(proyecto) else {
                continue; // the forge cannot tell: fail closed, no touch
            };
            for (id, datos) in grupo {
                let pr = entero(datos, "pr").unwrap_or(0);
                let head = texto(datos, "pr_head")
                    .filter(|s| !s.is_empty())
                    .unwrap_or("");
                if !abiertas.contains(&pr) {
                    continue;
                }
                if mundo.borrow().diff_vacio(proyecto, head) != Some(true) {
                    continue;
                }
                let ticket = texto(datos, "ticket")
                    .filter(|s| !s.is_empty())
                    .unwrap_or(id)
                    .to_string();
                let pm = texto(datos, "pm")
                    .filter(|s| !s.is_empty())
                    .unwrap_or(po)
                    .to_string();
                match mundo.borrow_mut().cerrar_pr(
                    proyecto,
                    pr,
                    &crate::pr_quieta::texto_cierre(pr, head),
                ) {
                    Ok(()) => {
                        salidas.push(format!(
                            "pr-quieta: PR #{pr} de {id} vacía contra main; cerrada en GitHub"
                        ));
                        avisos.push((
                            pm,
                            ticket,
                            format!(
                                "PR #{pr} de {id} cerrada en GitHub \
                                 (diff vacío contra main con recibo closed)."
                            ),
                        ));
                    }
                    Err(e) => avisos.push((
                        pm,
                        ticket.clone(),
                        format!(
                            "[encargo] {ticket}: el motor no pudo cerrar la PR #{pr} \
                             vacía de {id}: {e}."
                        ),
                    )),
                }
            }
        }
        salidas
    }
}

// ---------------------------------------------------------------- registrar

/// Last re-register of a quiet PR: gives the gate its window.
pub const MARCA_REGISTRO: &str = "registro_quieta_ts";
/// `(pr, head, motivo)` of the last red comment on the PR.
pub const MARCA_RECHAZO_GITHUB: &str = "merge_github_rechazo";
/// `(pr, head, url)` of the signature request.
pub const MARCA_FIRMA_GITHUB: &str = "merge_github_firma_pedida";
/// Batch lines (`lote-*`).
pub const PREFIJO_LOTE: &str = "lote-";

/// Seconds since the epoch of a number or an ISO-8601 text.
pub fn epoch(valor: Option<&Value>) -> Option<f64> {
    let v = valor?;
    v.as_f64()
        .or_else(|| v.as_str().and_then(relay_core::epoch_of).map(|e| e as f64))
}

/// The owner's `/merge` bound to the PR's last commit: its https URL.
///
/// Counts a comment only if its body without blanks is exactly `/merge`, its
/// author is `dueno` and it was written after the last commit's committer
/// date. Any doubt (odd data, unreadable dates, no URL) is no: fail closed.
#[must_use]
pub fn merge_del_dueno(comentarios: &Value, commits: &Value, dueno: &str) -> Option<String> {
    let esperado = dueno.trim().to_lowercase();
    if esperado.is_empty() {
        return None;
    }
    let cabeza = commits
        .as_array()?
        .last()?
        .pointer("/commit/committer/date")
        .and_then(Value::as_str)
        .and_then(relay_core::epoch_of)?;
    for c in comentarios.as_array()? {
        if !c.is_object() {
            return None; // doubt: fail closed
        }
        let cuerpo = c.get("body").and_then(Value::as_str).unwrap_or("");
        if cuerpo.split_whitespace().collect::<String>() != "/merge" {
            continue;
        }
        let autor = c
            .pointer("/user/login")
            .and_then(Value::as_str)
            .unwrap_or("");
        if autor.trim().to_lowercase() != esperado {
            continue;
        }
        let creado = c
            .get("created_at")
            .and_then(Value::as_str)
            .and_then(relay_core::epoch_of);
        let url = c.get("html_url").and_then(Value::as_str).unwrap_or("");
        if creado.is_some_and(|t| t > cabeza) && url.starts_with("https://") {
            return Some(url.to_string());
        }
    }
    None
}

/// LOTE-RETRY-PROPIO: the branch of the open PR the request works on.
pub fn pr_propia(datos: &Value) -> Option<String> {
    if verdadero(datos, "pr_retry") || verdadero(datos, "rama_pr") {
        return Some(
            texto(datos, "rama_pr")
                .filter(|s| !s.is_empty())
                .map_or_else(
                    || {
                        format!(
                            "PR #{}",
                            datos.get("pr_retry").cloned().unwrap_or(Value::Null)
                        )
                    },
                    str::to_string,
                ),
        );
    }
    let pr = entero(datos, "pr").or_else(|| entero(datos, "pr_abierta"));
    if let Some(pr) = pr {
        if texto(datos, "linea")
            .filter(|s| !s.is_empty())
            .is_some_and(|l| l.starts_with(PREFIJO_LOTE))
        {
            return Some(format!("PR #{pr}"));
        }
    }
    let rama = texto(datos, "branch")
        .filter(|s| !s.is_empty())
        .unwrap_or("");
    match texto(datos, "id").filter(|s| !s.is_empty()) {
        Some(id) if rama.starts_with("dev/") && rama != format!("dev/{id}") => {
            Some(rama.to_string())
        }
        _ => None,
    }
}

/// Rule 2: delivered without PR → open and register it; the owner's `/merge`
/// on a registered PR sends it to `mergear` (gate over F, push of that F).
pub struct Registrar<'a> {
    pub mundo: &'a RefCell<dyn Mundo + 'a>,
    /// Snapshot of every receipt of the pass.
    pub recibos: &'a [(String, Value)],
    /// id → ticket of the launch log (receipts written without `ticket`).
    pub tickets: &'a std::collections::BTreeMap<String, String>,
    comentario: Option<String>,
}

impl<'a> Registrar<'a> {
    pub fn new(
        mundo: &'a RefCell<dyn Mundo + 'a>,
        recibos: &'a [(String, Value)],
        tickets: &'a std::collections::BTreeMap<String, String>,
    ) -> Self {
        Self {
            mundo,
            recibos,
            tickets,
            comentario: None,
        }
    }

    fn proyecto<'v>(entry: &'v Value, datos: &'v Value) -> &'v str {
        texto(entry, "project")
            .filter(|s| !s.is_empty())
            .or_else(|| texto(datos, "project").filter(|s| !s.is_empty()))
            .unwrap_or("")
    }

    /// MOTOR-MERGE-DESDE-GITHUB: the owner's `/merge` bound to the head he saw.
    fn comentario_merge(&self, entry: &Value, datos: &Value) -> Result<Option<String>, Falla> {
        let (Some(pr), Some(_)) = (
            entero(datos, "pr"),
            texto(datos, "pr_head").filter(|s| !s.is_empty()),
        ) else {
            return Ok(None);
        };
        let proyecto = Self::proyecto(entry, datos);
        let Some(nombre) = texto(datos, "pr_repo")
            .filter(|s| !s.is_empty())
            .filter(|_| !proyecto.is_empty())
        else {
            return Ok(None);
        };
        let Some(dueno) = nombre
            .split_once('/')
            .map(|(o, _)| o)
            .filter(|o| !o.is_empty())
        else {
            return Ok(None);
        };
        match self.mundo.borrow().conversacion(proyecto, nombre, pr) {
            Ok((comentarios, commits)) => match merge_del_dueno(&comentarios, &commits, dueno) {
                Some(url) if self.mundo.borrow().pr_abierta(proyecto, pr) == Some(true) => {
                    Ok(Some(url))
                }
                _ => Ok(None),
            },
            Err(Falla::Error(_)) => Ok(None),
            Err(espera) => Err(espera),
        }
    }

    fn firma_registrada(&self, datos: &Value, url: &str) -> bool {
        if !url.starts_with("https://") {
            return false;
        }
        let (pr, head) = (datos.get("pr"), datos.get("pr_head"));
        self.mundo.borrow().firmas().iter().any(|f| {
            f.get("pr") == pr
                && f.get("sha") == head
                && matches!(
                    texto(f, "por").filter(|s| !s.is_empty()),
                    Some("po" | "tecnica")
                )
                && texto(f, "nota")
                    .filter(|s| !s.is_empty())
                    .is_some_and(|n| n.contains(url))
        })
    }

    fn gate_vigente(&self, entry: &Value, datos: &Value, ahora: f64) -> bool {
        let Some(head) = texto(datos, "pr_head").filter(|s| !s.is_empty()) else {
            return false;
        };
        let proyecto = Self::proyecto(entry, datos);
        let tope = self.mundo.borrow().tope_gate_s(proyecto);
        if epoch(datos.get(MARCA_REGISTRO)).is_some_and(|ts| ahora - ts <= tope) {
            return true;
        }
        let Some(filas) = self.mundo.borrow().filas_gate(proyecto) else {
            return true;
        };
        let mut arbol: Option<Option<String>> = None;
        for fila in filas.iter().rev() {
            let sha = texto(fila, "sha")
                .filter(|s| !s.is_empty())
                .or_else(|| texto(fila, "head").filter(|s| !s.is_empty()));
            if sha != Some(head) || !verdadero(fila, "resultado") {
                continue;
            }
            let sello = epoch(fila.get("fin_ts"))
                .or_else(|| epoch(fila.get("fin")))
                .or_else(|| epoch(fila.get("inicio")));
            if sello.is_none_or(|s| ahora - s <= tope) {
                return true;
            }
            let arbol =
                arbol.get_or_insert_with(|| self.mundo.borrow().arbol_de_main(proyecto, head));
            if arbol.is_some() && texto(fila, "tree").filter(|s| !s.is_empty()) == arbol.as_deref()
            {
                return true;
            }
        }
        false
    }

    fn quieta(&self, entry: &Value, datos: &Value, ahora: f64) -> bool {
        texto(entry, "linea").filter(|s| !s.is_empty()).is_none()
            && texto(datos, "status").filter(|s| !s.is_empty()) == Some("delivered")
            && verdadero(datos, "pr")
            && verdadero(datos, "pr_head")
            && datos.get("commit") != datos.get("pr_head")
            && !["reubicada", "reubicando", "excepcion", "espera"]
                .iter()
                .any(|k| verdadero(datos, k))
            && !self.gate_vigente(entry, datos, ahora)
    }

    /// Why it is not registered today, and whether only the PM can solve it.
    fn motivo_espera(&self, entry: &Value, datos: &Value) -> Option<(String, bool)> {
        let linea = texto(entry, "linea").filter(|s| !s.is_empty());
        let id = texto(datos, "id").filter(|s| !s.is_empty()).unwrap_or("");
        let pendientes = linea.map_or(0, |l| {
            pendientes(self.recibos, l)
                .iter()
                .filter(|p| p.as_str() != id)
                .count()
        });
        let registro = linea.and_then(|l| self.mundo.borrow().linea(l));
        relay_request::register_pr::validacion::motivo_espera(
            texto(datos, "status")
                .filter(|s| !s.is_empty())
                .unwrap_or(""),
            entero(datos, "pr"),
            linea,
            id,
            pendientes,
            linea.and_then(|l| pr_de_linea(self.recibos, l)),
            linea.is_some()
                && self.mundo.borrow().estado_fila(entry).as_deref() == Some("returned"),
            registro.is_some() || linea.is_none(),
            registro
                .as_ref()
                .and_then(|r| texto(r, "status").filter(|s| !s.is_empty())),
            verdadero(datos, "linea_integrada"),
        )
    }

    fn espera_registro(
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
        motivo: &str,
        salida: bool,
    ) {
        let nueva = json!({"regla": "registrar", "motivo": motivo, "commit": datos.get("commit")});
        if datos.get("espera") == Some(&nueva) {
            return;
        }
        *datos = ctx.proyectar(datos, json!({"espera": nueva}), &[]);
        if salida {
            let pid = texto(datos, "id")
                .filter(|s| !s.is_empty())
                .unwrap_or("")
                .to_string();
            let ticket = ticket_de(entry, datos, &pid).to_string();
            let i = ctx.inbox.display().to_string();
            let texto = format!(
                "[encargo] {ticket}: entregado sin PR y sin salida automática en registrar: {motivo}. \
                 Resuélvelo con `relay dev_worktree registrar-pr {i} --pedido {pid} --pr <N> --sha <SHA>`, \
                 `relay dev_worktree integrar {i} {pid}` o \
                 `relay dev_worktree descartar {i} --pedido {pid} --causa CAUSA` \
                 (CAUSA de la lista cerrada: rojo-dev|alcance-partido|bug-flujo|choque-pr|premisa-falsa)"
            );
            let pm = pm_de(entry, datos, ctx.po).to_string();
            ctx.efectos.avisar(&pm, &ticket, None, &texto);
        }
    }

    fn pedir_firma(ctx: &mut Contexto, datos: &mut Value, url: &str) {
        let (pr, head) = (
            entero(datos, "pr").unwrap_or(0),
            texto(datos, "pr_head")
                .filter(|s| !s.is_empty())
                .unwrap_or(""),
        );
        let marca = json!({"pr": pr, "head": head, "nota": url});
        if datos.get(MARCA_FIRMA_GITHUB) == Some(&marca) {
            return;
        }
        let corto = &head[..head.len().min(12)];
        let texto = format!(
            "[encargo] el dueño escribió /merge en la PR #{pr} sobre {corto}: firma con el escritor \
             existente — `relay dev_worktree aprobar {} --pr {pr} --sha {head} --nota \"comentario /merge \
             del dueño en GitHub: {url}\"` — y el motor la mergea con gate.",
            ctx.inbox.display()
        );
        let ticket = texto_o(datos, "ticket");
        let po = ctx.po.to_string();
        ctx.efectos.avisar(&po, &ticket, None, &texto);
        *datos = ctx.proyectar(datos, json!({MARCA_FIRMA_GITHUB: marca}), &[]);
    }

    fn devolver_rojo(
        &mut self,
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
        detalle: &str,
    ) -> Result<(), Falla> {
        let (pr, head) = (
            entero(datos, "pr").unwrap_or(0),
            texto(datos, "pr_head")
                .filter(|s| !s.is_empty())
                .unwrap_or("")
                .to_string(),
        );
        let detalle = detalle.trim();
        let motivo: String = detalle
            .lines()
            .next()
            .unwrap_or("sin detalle")
            .chars()
            .take(400)
            .collect();
        let marca = json!({"pr": pr, "head": head, "motivo": motivo});
        if datos.get(MARCA_RECHAZO_GITHUB) == Some(&marca) {
            return Ok(());
        }
        let log: String = detalle.chars().take(1500).collect();
        let texto = format!(
            "🔴 MOTOR-MERGE-DESDE-GITHUB: gate en rojo sobre la fusión F de {}; no se mergeó. \
             Veredicto: {motivo}. Log: {log}. Corrige y escribe un /merge nuevo sobre el head \
             para que el motor lo reintente.",
            &head[..head.len().min(12)]
        );
        match self
            .mundo
            .borrow_mut()
            .comentar(Self::proyecto(entry, datos), pr, &texto)
        {
            Ok(()) => {
                *datos = ctx.proyectar(datos, json!({MARCA_RECHAZO_GITHUB: marca}), &[]);
                Ok(())
            }
            Err(Falla::Error(_)) => Ok(()), // a failing `gh` does not undo the rejection
            Err(espera) => Err(espera),
        }
    }

    /// Closes the open PR of the requests this one superseded.
    fn cerrar_superseded(
        &mut self,
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
        pr_nueva: u64,
    ) {
        if texto(entry, "linea").filter(|s| !s.is_empty()).is_some() {
            return;
        }
        let id = texto(datos, "id")
            .filter(|s| !s.is_empty())
            .unwrap_or("")
            .to_string();
        let ticket_de_recibo = |pid: &str, d: &Value| {
            texto(d, "ticket")
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| self.tickets.get(pid).cloned())
        };
        let Some(ticket) = ticket_de_recibo(&id, datos) else {
            return;
        };
        let mut objetivos = Vec::new();
        for (pid, otro) in self.recibos {
            if texto(otro, "status").filter(|s| !s.is_empty()) != Some("superseded")
                || texto(otro, "superseded_by").filter(|s| !s.is_empty()) != Some(id.as_str())
                || ticket_de_recibo(pid, otro).as_deref() != Some(ticket.as_str())
            {
                continue;
            }
            let Some(anterior) = entero(otro, "pr").or_else(|| entero(otro, "pr_abierta")) else {
                continue;
            };
            if anterior == pr_nueva {
                continue;
            }
            let proyecto = texto(otro, "project")
                .filter(|s| !s.is_empty())
                .unwrap_or(Self::proyecto(entry, datos))
                .to_string();
            objetivos.push((anterior, proyecto));
        }
        let mut fallos = Vec::new();
        for (anterior, proyecto) in objetivos {
            if self.mundo.borrow().pr_abierta(&proyecto, anterior) != Some(true) {
                continue;
            }
            if let Err(e) = self.mundo.borrow_mut().cerrar_pr(
                &proyecto,
                anterior,
                &format!("Reemplazada por #{pr_nueva} ({id})"),
            ) {
                fallos.push(format!("#{anterior}: {e}"));
            }
        }
        if !fallos.is_empty() {
            *datos = ctx.proyectar(datos, json!({"cierre_pr_fallido": fallos}), &[]);
        }
    }
}

fn texto_o(datos: &Value, clave: &str) -> String {
    texto(datos, clave)
        .filter(|s| !s.is_empty())
        .unwrap_or("")
        .to_string()
}

impl Regla for Registrar<'_> {
    fn nombre(&self) -> &'static str {
        "registrar"
    }

    fn aplica(
        &mut self,
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
    ) -> Result<bool, Falla> {
        self.comentario = None;
        if texto(datos, "status").filter(|s| !s.is_empty()) != Some("delivered") {
            return Ok(false);
        }
        if let Some(url) = self.comentario_merge(entry, datos)? {
            self.comentario = Some(url);
            return Ok(true);
        }
        let linea = texto(entry, "linea").filter(|s| !s.is_empty());
        // RE-REGISTRA-REUBICADA: a registered PR whose head changed.
        if linea.is_none()
            && verdadero(datos, "pr")
            && verdadero(datos, "pr_head")
            && verdadero(datos, "reubicada")
            && datos.get("commit") != datos.get("pr_head")
            && !verdadero(datos, "reubicando")
        {
            return Ok(true);
        }
        if self.quieta(entry, datos, ctx.ahora) {
            return Ok(true);
        }
        if verdadero(datos, "pr") {
            return Ok(false);
        }
        // RETRY-PR-ABIERTA-REGISTRA: a batch retry with its own PR registers by itself.
        if texto(datos, "linea")
            .filter(|s| !s.is_empty())
            .is_some_and(|l| l.starts_with(PREFIJO_LOTE))
            && pr_propia(datos).is_some()
        {
            return Ok(true);
        }
        let Some(linea) = linea else {
            return Ok(true);
        };
        if verdadero(datos, "linea_integrada") && pendientes(self.recibos, linea).is_empty() {
            return Ok(true);
        }
        if let Some((motivo, pm)) = self.motivo_espera(entry, datos) {
            Self::espera_registro(ctx, entry, datos, &motivo, pm);
        }
        Ok(false)
    }

    fn avanzar(
        &mut self,
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
    ) -> Result<(), Falla> {
        let inbox = ctx.inbox.display().to_string();
        let id = texto_o(datos, "id");
        let comentario = match self.comentario.take() {
            Some(url) => Some(url),
            None => self.comentario_merge(entry, datos)?,
        };
        if let Some(url) = comentario {
            let pr = entero(datos, "pr").unwrap_or(0);
            let head = texto_o(datos, "pr_head");
            if !self.firma_registrada(datos, &url) {
                Self::pedir_firma(ctx, datos, &url);
                return Err(Falla::Espera {
                    tipo: "firma".into(),
                    de: json!(pr),
                    motivo: format!(
                        "PR #{pr}: /merge del dueño espera la firma del PO sobre {}",
                        &head[..head.len().min(12)]
                    ),
                });
            }
            let numero = pr.to_string();
            let salida = self.mundo.borrow_mut().relay(&[
                "dev_worktree",
                "mergear",
                &inbox,
                "--pr",
                &numero,
                "--head",
                &head,
                "--merge-auto",
            ]);
            return match salida {
                Ok(_) => Ok(()),
                Err(Falla::Error(detalle)) => {
                    self.devolver_rojo(ctx, entry, datos, &detalle)?;
                    Err(Falla::Espera {
                        tipo: "merge".into(),
                        de: json!(pr),
                        motivo: format!("merge de GitHub en rojo: {detalle}"),
                    })
                }
                Err(espera) => Err(espera),
            };
        }
        let linea = texto(entry, "linea")
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let quieta = self.quieta(entry, datos, ctx.ahora);
        let resultado = (|| {
            let (pr, sha) = if quieta {
                let pr = entero(datos, "pr").unwrap_or(0);
                (
                    pr,
                    self.mundo
                        .borrow()
                        .head_real(Self::proyecto(entry, datos), pr)?,
                )
            } else {
                self.mundo
                    .borrow_mut()
                    .asegurar(linea.as_deref().unwrap_or(&id), self.recibos)?
            };
            let (pr_txt, quien, nombre) = match &linea {
                Some(l) => (pr.to_string(), "--linea", l.clone()),
                None => (pr.to_string(), "--pedido", id.clone()),
            };
            self.mundo.borrow_mut().relay(&[
                "dev_worktree",
                "registrar-pr",
                &inbox,
                quien,
                &nombre,
                "--pr",
                &pr_txt,
                "--sha",
                &sha,
            ])?;
            Ok(pr)
        })();
        match resultado {
            Ok(pr) => {
                self.cerrar_superseded(ctx, entry, datos, pr);
                if quieta {
                    *datos = ctx.proyectar(datos, json!({MARCA_REGISTRO: ctx.ahora}), &[]);
                }
                Ok(())
            }
            Err(Falla::Error(motivo)) if linea.is_none() => Err(Falla::Error(format!(
                "{motivo} Si main avanzó con conflicto, reubica el pedido {id} en su worktree con \
                 `relay dev_worktree reubicar {inbox} --pedido {id}`; si la fusión es limpia, no \
                 reubiques. Tras reubicar, el motor empuja y re-registra solo: no corras registrar-pr"
            ))),
            Err(otra) => Err(otra),
        }
    }
}

// ---------------------------------------------------------------- reglas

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
        let proyecto = texto(entry, "project")
            .filter(|s| !s.is_empty())
            .or_else(|| texto(datos, "project").filter(|s| !s.is_empty()))
            .unwrap_or("")
            .to_string();
        let base = texto(entry, "base")
            .filter(|s| !s.is_empty())
            .or_else(|| texto(datos, "base").filter(|s| !s.is_empty()))
            .unwrap_or("")
            .to_string();
        let head = texto(datos, "commit")
            .filter(|s| !s.is_empty())
            .unwrap_or("")
            .to_string();
        let dir = texto(entry, "directory")
            .filter(|s| !s.is_empty())
            .or_else(|| texto(datos, "directory").filter(|s| !s.is_empty()))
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

// ---------------------------------------------------------------- entrega autorizada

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
        let head = texto(datos, "commit")
            .filter(|s| !s.is_empty())
            .unwrap_or("")
            .to_string();
        let tipo = texto(datos, "espera_autorizacion")
            .filter(|s| !s.is_empty())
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
        let id = texto(datos, "id")
            .filter(|s| !s.is_empty())
            .unwrap_or("")
            .to_string();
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

// ---------------------------------------------------------------- lanzar

/// Pure decision of the `lanzar` rule over the `lanzables` projection: the
/// ticket of the first row without a block motive.
///
/// `evaluar` already folds the machine quota into the motives, so a free
/// quota with a launchable request reads exactly as one `None` motive; a
/// full quota or a blocked board leaves no `None` behind.
#[must_use]
pub fn lanzar_first(filas: &[crate::lanzables::Fila]) -> Option<&str> {
    filas
        .iter()
        .find(|f| f.motivo.is_none())
        .map(|f| f.ticket.as_str())
}

/// One `lanzar` tick of the motor: the same native tick `relay lanzar`
/// runs, once (single launcher under the queue lock, quota,
/// `Harness::lanzar`, receipt). It runs when the projection leaves a row
/// unblocked or when the queue holds requests a PM already enqueued
/// (`pendiente`): the PM's own consumer gives up after a few empty passes on
/// a full quota, and only the motor's tick takes the queue once a slot frees
/// (2026-12-09: seven enqueued requests waited an hour with room). Otherwise
/// it is skipped; `vista` keeps one line per exhausted harness.
pub fn lanzar_tick(
    tick: &mut impl crate::lanzador::uno::Tick,
    filas: &[crate::lanzables::Fila],
    vista: &mut BTreeSet<String>,
    pendiente: bool,
) -> crate::lanzador::uno::Resultado {
    if lanzar_first(filas).is_none() && !pendiente {
        return crate::lanzador::uno::Resultado::Vacio;
    }
    crate::lanzador::uno::uno(tick, vista)
}
