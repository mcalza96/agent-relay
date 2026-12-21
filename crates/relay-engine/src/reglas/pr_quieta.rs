use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use crate::avanzar::{pm_de, ticket_de, Contexto, Falla, Regla};
use relay_core::json::texto_lleno;

use super::{entero, verdadero, Mundo};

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
    paso: relay_engine_base::pr_quieta::Paso,
    dueno: relay_engine_base::pr_quieta::Dueno,
    /// Clock origin of the step: the round's close for `firma-pedida`.
    desde: Option<f64>,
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
        texto_lleno(entry, "project")
            .or_else(|| texto_lleno(datos, "project"))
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
    fn decision(
        &mut self,
        entry: &Value,
        datos: &Value,
        id: &str,
        ahora: f64,
    ) -> Option<VistaQuieta> {
        if let Some((guardado, vista)) = self.vista.as_ref() {
            if guardado == id {
                return vista.clone();
            }
        }
        let vista = self.decision_fria(entry, datos, ahora);
        self.vista = Some((id.to_string(), vista.clone()));
        vista
    }

    fn decision_fria(&mut self, entry: &Value, datos: &Value, ahora: f64) -> Option<VistaQuieta> {
        let pr = entero(datos, "pr")?;
        let head = texto_lleno(datos, "pr_head")?.to_string();
        let proyecto = Self::proyecto(entry, datos).to_string();
        if !self.abiertas(&proyecto)?.contains(&pr) {
            return None;
        }
        // Item 7: the signature step waits for the head's lens round (same
        // reader as `aprobar` and the signature request); its clock starts
        // when the round closes or expires.
        let espera = self
            .mundo
            .borrow()
            .espera_firma(&proyecto, pr, &head, ahora);
        let (ronda_en_curso, ronda_desde) = match &espera {
            Some(e) if !e.debida => (true, None),
            Some(e) => (false, e.desde_s),
            None => (false, None),
        };
        let e = relay_engine_base::pr_quieta::Entrada {
            pr_abierta: true,
            // Only the gate rows judge red: the receipt's `rojo` field is
            // the red-check record `registrar-pr` writes on every
            // registration, never a verdict.
            gate_rojo: self.mundo.borrow().gate_rojo(&proyecto, pr, &head),
            gate_verde: self.mundo.borrow().gate_verde(&proyecto, pr, &head),
            firma_pedida: true,
            ronda_en_curso,
            ronda_desde,
            firmada: self.mundo.borrow().firmado_pr(pr, &head),
            merge_encolado: Self::merge_encolado(datos),
            merge_en_cola: self.mundo.borrow().merge_en_cola(&proyecto, pr, &head),
            diff_vacio: false,
            recibo_cerrado: false,
        };
        let (paso, dueno) = relay_engine_base::pr_quieta::decidir(&e)?;
        Some(VistaQuieta {
            proyecto,
            paso,
            dueno,
            desde: if paso == relay_engine_base::pr_quieta::Paso::FirmaPedida {
                ronda_desde
            } else {
                None
            },
        })
    }
}

impl Regla for PrQuieta<'_> {
    fn nombre(&self) -> &'static str {
        "pr_quieta"
    }

    fn aplica(
        &mut self,
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
    ) -> Result<bool, Falla> {
        if !matches!(texto_lleno(datos, "status"), Some("delivered" | "verified")) {
            return Ok(false);
        }
        if texto_lleno(datos, "pr_head").is_none() || entero(datos, "pr").is_none() {
            return Ok(false);
        }
        let id = texto_lleno(datos, "id").unwrap_or("").to_string();
        if self.decision(entry, datos, &id, ctx.ahora).is_some() {
            return Ok(true);
        }
        Ok(datos
            .get(relay_engine_base::pr_quieta::MARCA_QUIETA)
            .is_some())
    }

    fn avanzar(
        &mut self,
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
    ) -> Result<(), Falla> {
        let id = texto_lleno(datos, "id").unwrap_or("").to_string();
        let pr = entero(datos, "pr").unwrap_or(0);
        let head = texto_lleno(datos, "pr_head").unwrap_or("").to_string();
        let Some(v) = self.decision(entry, datos, &id, ctx.ahora) else {
            if datos
                .get(relay_engine_base::pr_quieta::MARCA_QUIETA)
                .is_some()
            {
                *datos = ctx.proyectar(
                    datos,
                    json!({}),
                    &[relay_engine_base::pr_quieta::MARCA_QUIETA],
                );
            }
            return Ok(());
        };
        let (paso, dueno) = (v.paso, v.dueno);
        let marca = datos
            .get(relay_engine_base::pr_quieta::MARCA_QUIETA)
            .cloned()
            .unwrap_or(Value::Null);
        if relay_engine_base::pr_quieta::misma_marca(&marca, pr, &head, paso) {
            // A running round is not a step to escalate: its mark is only
            // the record of «lentes en curso» (item 7).
            if paso == relay_engine_base::pr_quieta::Paso::LentesEnCurso {
                return Ok(());
            }
            let tope = self.mundo.borrow().tope_quieta_s(&v.proyecto);
            if relay_engine_base::pr_quieta::vencida(&marca, ctx.ahora, tope) {
                let ticket = ticket_de(entry, datos, &id).to_string();
                let buzon = match dueno {
                    relay_engine_base::pr_quieta::Dueno::Pm => {
                        pm_de(entry, datos, ctx.po).to_string()
                    }
                    relay_engine_base::pr_quieta::Dueno::Po => ctx.po.to_string(),
                    relay_engine_base::pr_quieta::Dueno::Nadie => return Ok(()),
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
                *datos = ctx.proyectar(
                    datos,
                    json!({relay_engine_base::pr_quieta::MARCA_QUIETA: aviso}),
                    &[],
                );
            }
            return Ok(());
        }
        let desde = if paso == relay_engine_base::pr_quieta::Paso::FirmaPedida {
            v.desde.map_or(ctx.ahora, |d| d.min(ctx.ahora))
        } else {
            ctx.ahora
        };
        *datos = ctx.proyectar(
            datos,
            json!({relay_engine_base::pr_quieta::MARCA_QUIETA: relay_engine_base::pr_quieta::marca_nueva(pr, &head, paso, desde)}),
            &[],
        );
        Ok(())
    }
}

impl PrQuieta<'_> {
    /// Retires the PRs of `closed` receipts whose diff against main is
    /// empty (the pass skips final receipts, so the rule above never sees
    /// them): the forge close plus one notice per PR; a failed close is
    /// reported and retried next tick, a PR the forge already merged or
    /// closed needs nothing. One open-PR listing per project per tick:
    /// receipts are grouped first, the forge is never asked per receipt.
    /// Returns one motor-log line per closed PR.
    pub fn barrer(
        recibos: &[(String, Value)],
        mundo: &RefCell<dyn Mundo + '_>,
        po: &str,
        avisos: &mut Vec<(String, String, Option<String>, String)>,
    ) -> Vec<String> {
        let mut por_proyecto: BTreeMap<String, Vec<&(String, Value)>> = BTreeMap::new();
        for recibo in recibos {
            let datos = &recibo.1;
            let Some(estado) = texto_lleno(datos, "status") else {
                continue;
            };
            if relay_log::consultas::normalizar(estado) != "closed" {
                continue;
            }
            let (Some(pr), Some(head)) = (entero(datos, "pr"), texto_lleno(datos, "pr_head"))
            else {
                continue;
            };
            if pr == 0 || head.is_empty() {
                continue;
            }
            let proyecto = texto_lleno(datos, "project").unwrap_or("");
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
                let head = texto_lleno(datos, "pr_head").unwrap_or("");
                if !abiertas.contains(&pr) {
                    continue;
                }
                if mundo.borrow().diff_vacio(proyecto, head) != Some(true) {
                    continue;
                }
                let ticket = texto_lleno(datos, "ticket").unwrap_or(id).to_string();
                let pm = texto_lleno(datos, "pm").unwrap_or(po).to_string();
                match mundo.borrow_mut().retirar_pr(
                    proyecto,
                    pr,
                    &relay_engine_base::pr_quieta::texto_cierre(pr, head),
                ) {
                    Ok(true) => {
                        salidas.push(format!(
                            "pr-quieta: PR #{pr} de {id} vacía contra main; cerrada en GitHub"
                        ));
                        avisos.push((
                            pm,
                            ticket,
                            Some(format!("pr-quieta:cerrada:{pr}")),
                            format!(
                                "PR #{pr} de {id} cerrada en GitHub \
                                 (diff vacío contra main con recibo closed)."
                            ),
                        ));
                    }
                    // The forge already has it merged/closed: nothing to do.
                    Ok(false) => {}
                    Err(e) => avisos.push((
                        pm,
                        ticket.clone(),
                        Some(format!("pr-quieta:error:{pr}")),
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
