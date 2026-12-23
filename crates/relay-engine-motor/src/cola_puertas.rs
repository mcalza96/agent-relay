//! The queue gates of the engine: one claimed delivery row and one
//! claimed merge row, translated to the row state the queue records.
//!
//! This is the production body behind the `relay gate_cola ejecutar`
//! doors: `entrega` runs `delivery::deliver` and records a green
//! delivery through the injected registration (the one both delivery
//! lanes share); `fusion` decides a PR finished outside the queue,
//! brings the base over, runs the merge chain
//! (`merge_cadena::fusionar`) with the full suite as its gate, and
//! closes after the push. Every result becomes a typed [`RowOutcome`];
//! [`RowOutcome::row`] is the single place that names the queue states.

#![forbid(unsafe_code)]

use relay_gate::cola::Entrada;
use relay_gate::tree::Disco;
use relay_gate::{cola_io, cola_reintento, delivery};
use relay_git::arbol::GitCli;
use relay_git::fusion::{es_fallo_credenciales, traer_main, FETCH_SIN_CREDENCIALES};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The state one queue row ends in, with its detail line. Typed so the
/// caller never rebuilds the state from a string pair.
#[derive(Debug, PartialEq)]
pub enum RowOutcome {
    Ok(String),
    Red(String),
    Interrupted(String),
    Replaced(String),
    Error(String),
    /// The required forge checks of the head are still running or absent
    /// (or the forge is not answering): the row waits without spending
    /// its gate and without holding its turn; the queue runner gives it
    /// back to `encolado` with a due time instead of closing it.
    Waiting(String),
    /// Low free disk stopped the gate before it started
    /// (GATE-DISCO-SE-REINTENTA): like [`RowOutcome::Waiting`], the row
    /// waits without spending its gate; the numbers travel with it so
    /// `relay estado` can name the space it waits for.
    DiscoBajo {
        detalle: String,
        libre_gb: f64,
        min_gb: f64,
    },
}

impl RowOutcome {
    /// The `(estado, detalle)` pair the queue row records.
    #[must_use]
    pub fn row(self) -> (String, String) {
        let (state, detail) = match self {
            RowOutcome::Ok(d) => ("ok", d),
            RowOutcome::Red(d) => ("rojo", d),
            RowOutcome::Interrupted(d) => ("interrumpido", d),
            RowOutcome::Replaced(d) => ("reemplazado", d),
            RowOutcome::Error(d) => ("error", d),
            RowOutcome::Waiting(d) => ("esperando-ci", d),
            RowOutcome::DiscoBajo { detalle, .. } => ("esperando-disco", detalle),
        };
        (state.to_string(), detail)
    }
}

fn first_line(text: &str) -> String {
    relay_core::texto::primera_linea(text, "error")
}

fn text_of(fila: &Entrada, key: &str) -> Option<String> {
    fila.resto
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// The project a queue row belongs to.
pub fn project_of(fila: &Entrada) -> PathBuf {
    PathBuf::from(cola_reintento::proyecto(fila))
}

/// The request checkout a queue row names (`root`), when it carries one.
pub fn root_of(fila: &Entrada) -> Option<PathBuf> {
    text_of(fila, "root").map(PathBuf::from)
}

/// A fetch failure as a queue outcome: a credentials/authentication
/// failure is infrastructure with its motive on the first attempt
/// (interrupted, never retried right away); a transient failure also
/// goes back interrupted so the queue retries it with backoff. The
/// classification lives in `relay-git`, never here.
pub fn fetch_outcome(raw_detail: &str) -> RowOutcome {
    let first = first_line(raw_detail);
    if es_fallo_credenciales(raw_detail) {
        RowOutcome::Interrupted(format!("{FETCH_SIN_CREDENCIALES}: {first}"))
    } else {
        RowOutcome::Interrupted(format!("fetch transitorio, reintento con espera: {first}"))
    }
}

/// One claimed delivery row. `register` records a green delivery (the
/// registration both delivery lanes share); it stays injected because
/// it lives in the CLI crate, above this one.
pub fn entrega(
    tool: &Path,
    home: Option<PathBuf>,
    disco: Disco,
    gestion: &Path,
    fila: &Entrada,
    register: &dyn Fn(&Entrada, &str) -> Result<(), String>,
) -> RowOutcome {
    let sha = fila
        .sha
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| fila.head.clone())
        .unwrap_or_default();
    let req = delivery::Request {
        project: project_of(fila),
        gestion: gestion.to_path_buf(),
        head: sha.clone(),
        ticket: fila.ticket.clone(),
        pr: fila.pr,
        gate_base: text_of(fila, "gate_base"),
        class: fila.clase.clone().unwrap_or_else(|| "mejora".to_string()),
        wait_s: fila
            .resto
            .get("espera_s")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        sha_dev: text_of(fila, "sha_dev"),
        home,
        disco,
        ..delivery::Request::default()
    };
    let outcome = delivery::deliver(&req, &GitCli, tool).map(|report| report.outcome);
    match delivery::Verdict::of(outcome) {
        delivery::Verdict::Green => {
            if let Err(e) = register(fila, &sha) {
                return RowOutcome::Error(first_line(&e));
            }
            RowOutcome::Ok(String::new())
        }
        delivery::Verdict::Red { detail, .. } => RowOutcome::Red(first_line(&detail)),
        delivery::Verdict::DiscoBajo {
            detalle,
            libre_gb,
            min_gb,
        } => {
            anotar_disco(gestion, &fila.id, libre_gb, min_gb);
            RowOutcome::DiscoBajo {
                detalle: first_line(&detalle),
                libre_gb,
                min_gb,
            }
        }
        delivery::Verdict::Interrupted(detail) => RowOutcome::Interrupted(first_line(&detail)),
        delivery::Verdict::Refused(detail) | delivery::Verdict::Error(detail) => {
            RowOutcome::Error(first_line(&detail))
        }
    }
}

/// What the forge says about a PR the queue row still holds.
#[derive(Debug, PartialEq, Eq)]
pub enum OutsideQueue {
    /// Merged: the merge commit the one close takes.
    Merged(String),
    /// Closed without merge: nothing to gate, the reconciler discards it.
    Closed(String),
}

/// The row's state from one forge PR view: an open PR owes its gate
/// (`None` here); a merged one owes its close.
pub fn classify_outside(pr: u64, view: &relay_git::github::pulls::Vista) -> Option<OutsideQueue> {
    if view.abierta {
        return None;
    }
    if !view.mergeada {
        return Some(OutsideQueue::Closed(format!(
            "PR #{pr} ya no está abierta (mergeada o cerrada fuera de la cola): sin gate"
        )));
    }
    Some(match &view.merge {
        Some(merge) => OutsideQueue::Merged(merge.clone()),
        None => OutsideQueue::Closed(format!(
            "PR #{pr} mergeada sin sha de merge legible: sin gate"
        )),
    })
}

/// The row's state when the forge sees PR `pr` already finished; a read
/// failure is not that (the chain runs and checks the head itself).
fn outside_queue(forge: &dyn relay_core::GitHub, project: &Path, pr: u64) -> Option<OutsideQueue> {
    let repo = project.to_str()?;
    let view = relay_git::github::pulls::vista(forge, repo, pr).ok()?;
    classify_outside(pr, &view)
}

/// The one forge-check decision of a merge row (MERGE-ESPERA-CI), shared by
/// the single path ([`fusion`]) and the batch admission
/// (`relay-cli`'s `lote_admision`): the project's `[merge_ci]` key read
/// tolerantly (a checkout carrying newer keys never blocks the gate),
/// absent or without checks stays [`DecisionCi::SinClave`] and the forge
/// is not consulted. `desde` is the row's first waiting stamp.
pub fn decidir_ci(
    forge: &dyn relay_core::GitHub,
    project: &Path,
    head: &str,
    base: &str,
    desde: Option<f64>,
    ahora: f64,
) -> relay_git::github::chequeos::DecisionCi {
    use relay_git::github::chequeos::DecisionCi;
    let Some(cfg) = relay_config::proyecto::leer_tolerante(project)
        .ok()
        .and_then(|c| c.merge_ci)
        .filter(|c| c.activa())
    else {
        return DecisionCi::SinClave;
    };
    relay_git::github::chequeos::decision(
        forge,
        &project.to_string_lossy(),
        &relay_git::github::chequeos::Consulta {
            head,
            base,
            checks: &cfg.checks,
            espera_min: cfg.espera_min_efectiva(),
            desde,
            ahora,
        },
    )
}

/// Records a [`DecisionCi`] on the row: who it waits on and since when, or
/// the motive of a row that continued anyway. A green, keyless or red row
/// that was waiting has the wait cleared (a red row's detail travels in
/// the verdict, not on the row), so `pendientes` never reports a wait on
/// a check that already finished.
pub fn anotar_ci(
    place: &Place,
    fila: &Entrada,
    decision: &relay_git::github::chequeos::DecisionCi,
    ahora: f64,
) {
    use relay_git::github::chequeos::DecisionCi;
    match decision {
        DecisionCi::Esperando { chequeo } | DecisionCi::ForjaSinRespuesta { chequeo } => {
            let mut campos = serde_json::json!({"ci_espera": chequeo});
            if fila
                .resto
                .get("ci_espera_desde")
                .and_then(Value::as_f64)
                .is_none()
            {
                campos["ci_espera_desde"] = serde_json::json!(ahora);
            }
            place.publish(&fila.id, campos);
        }
        DecisionCi::Heredado { .. }
        | DecisionCi::Vencido { .. }
        | DecisionCi::ForjaSinRespuestaVencida { .. } => {
            place.publish(
                &fila.id,
                serde_json::json!({
                    "ci_motivo": decision.motivo(),
                    "ci_espera": null,
                    "ci_espera_desde": null,
                }),
            );
        }
        DecisionCi::Verde | DecisionCi::SinClave | DecisionCi::Rojo { .. } => {
            let tiene_espera = ["ci_espera", "ci_espera_desde", "ci_motivo"]
                .iter()
                .any(|k| fila.resto.get(*k).is_some_and(|v| !v.is_null()));
            if tiene_espera {
                place.publish(
                    &fila.id,
                    serde_json::json!({
                        "ci_espera": null,
                        "ci_espera_desde": null,
                        "ci_motivo": null,
                    }),
                );
            }
        }
    }
}

/// Where a merge runs: the project, its management and the skill tree
/// the gate runs under. The single and the batch world share every
/// effect through it (full-suite gate, live head, veto, row fields).
pub struct Place {
    pub project: PathBuf,
    pub gestion: PathBuf,
    pub root: PathBuf,
    pub tool: PathBuf,
    /// Free-disk measurement and floor the merge gate guard reads: the
    /// queue entry's injection, so a low-disk merge row waits typed.
    pub disco: Disco,
}

/// Merge `campos` into the queue row `fila` of `gestion`, under the one
/// queue lock. Non-object payloads write nothing.
fn publicar_campos(gestion: &Path, fila: &str, campos: Value) {
    let Value::Object(campos) = campos else {
        return;
    };
    let _ = cola_io::con_bloqueo(gestion, || {
        let mut filas = cola_io::leer(gestion)?;
        for f in filas.iter_mut().filter(|f| f.id == fila) {
            f.resto.extend(campos.clone());
        }
        cola_io::escribir(gestion, &filas)
    });
}

/// Record the low-disk wait's numbers on the row (GATE-DISCO-SE-REINTENTA),
/// so `relay estado` names the free space and the floor while the row
/// waits. Cleared when the row is next claimed or retried as a new row.
fn anotar_disco(gestion: &Path, fila: &str, libre_gb: f64, min_gb: f64) {
    publicar_campos(
        gestion,
        fila,
        serde_json::json!({"disco_libre_gb": libre_gb, "disco_min_gb": min_gb}),
    );
}

impl Place {
    /// `filas` are the `(PR, row)` pairs the fusion carries: the veto over
    /// any of them ends the gate at the next phase boundary.
    pub fn gate(
        &self,
        numero: u64,
        candados_ok: Option<String>,
        espera_s: f64,
        (fusion, base, desde): (&str, &str, Option<&str>),
        lote: Option<relay_gate::delivery::Lote>,
        filas: &[(u64, &str)],
    ) -> relay_engine_merge::merge_cadena::Puerta {
        let g = relay_engine_merge::merge_cadena::PuertaMerge {
            project: &self.project,
            gestion: &self.gestion,
            tool: &self.tool,
            numero,
            ticket: None,
            candados_ok,
            lote,
            espera_s,
            disco: self.disco,
            retirada: &|| {
                filas.iter().find_map(|(pr, fila)| {
                    relay_engine_merge::merge_veto::veto_firme(&self.root, &self.gestion, *pr, fila)
                })
            },
        };
        relay_engine_merge::merge_cadena::puerta_completa(&g, fusion, base, desde)
    }

    pub fn current_head(&self, numero: u64) -> Option<String> {
        relay_git::github::pulls::identidad(
            &relay_git::github::GhCli,
            self.project.to_str()?,
            numero,
            false,
        )
        .ok()
        .map(|id| id.head.as_str().to_string())
    }

    pub fn veto(&self, numero: u64, fila: &str) -> Option<String> {
        relay_engine_merge::merge_veto::veto_merge(&self.root, &self.gestion, numero, Some(fila))
    }

    pub fn publish(&self, fila: &str, campos: Value) {
        publicar_campos(&self.gestion, fila, campos);
    }
}

/// The gate behind a merge chain: the full suite.
struct MergeWorld {
    place: Place,
    numero: u64,
    fila: String,
    /// The queue row's `candados_ok` seal, when enqueued with one.
    candados_ok: Option<String>,
    /// The queue row's wait in seconds, for the book row.
    espera_s: f64,
}

impl relay_engine_merge::merge_cadena::Mundo for MergeWorld {
    fn puerta(
        &self,
        fusion: &str,
        base: &str,
        desde: Option<&str>,
    ) -> relay_engine_merge::merge_cadena::Puerta {
        self.place.gate(
            self.numero,
            self.candados_ok.clone(),
            self.espera_s,
            (fusion, base, desde),
            None,
            &[(self.numero, &self.fila)],
        )
    }

    fn head_actual(&self) -> Option<String> {
        self.place.current_head(self.numero)
    }

    fn veto(&self) -> Option<String> {
        self.place.veto(self.numero, &self.fila)
    }

    fn publicar(&self, campos: Value) {
        self.place.publish(&self.fila, campos);
    }
}

/// Best-effort typed event for a merge verdict.
pub fn typed_verdict(root: &Path, pr: u64, head: &str, green: bool) -> usize {
    match relay_engine_entrega::alarma_merge::veredicto(root, pr, head, green) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("aviso: veredicto {pr}/{head}: {e}");
            0
        }
    }
}

/// Close after the push: the line or the request.
pub fn close_after_merge(
    fila: &Entrada,
    root: &Path,
    pr: u64,
    fusion: &str,
) -> Result<String, String> {
    use crate::tras_merge::Merge;
    // An away row stands for no request of its own: nothing to close but
    // the shared checkout, which would stay behind main until someone pulls
    // by hand. Unsynced (tracked changes) is reported, never an error: F is
    // on main. The exception is the PO's own request of the PR
    // (`PO-<pr>`, `pedido_propio`): `encolar_away` approved and queued it,
    // so this same turn closes it. Leaving it `EnColaMerge` with a delivered
    // receipt made the drainer's sweep queue a second row that only waited
    // its turn to close it.
    if relay_engine_entrega::merge_encolar::es_away(fila.resto.get("origen")) {
        let checkout = relay_engine_base::cierre_main::sincronizar(&GitCli, &project_of(fila))
            .map_or_else(|e| format!("checkout sin sincronizar: {e}"), |s| s.linea());
        let mut detalle = format!("F {fusion} (away #{pr}); {checkout}");
        let candados = text_of(fila, "origen_candados").or_else(|| text_of(fila, "candados_ok"));
        for id in relay_request::recibos::pedidos_de_pr(root, pr)
            .into_iter()
            .filter(|id| relay_engine::pedido_propio::es_id_propio(id))
        {
            let cierre = Merge::nuevo(&id, pr, fusion, candados.as_deref());
            let nota = receipt_line(crate::tras_merge::cerrar_tras_merge(root, &cierre)?);
            if !nota.is_empty() {
                detalle = format!("{detalle}; {nota}");
            }
        }
        return Ok(detalle);
    }
    let id = closing_request_id(fila);
    let candados = text_of(fila, "origen_candados").or_else(|| text_of(fila, "candados_ok"));
    let cierre = Merge::nuevo(&id, pr, fusion, candados.as_deref());
    crate::tras_merge::cerrar_tras_merge(root, &cierre).map(receipt_line)
}

/// The request the push closes: the origin's request, else the row's ticket.
fn closing_request_id(fila: &Entrada) -> String {
    if let Some(id) = text_of(fila, "request_id") {
        return id;
    }
    if let Some(origen) = fila.resto.get("origen") {
        if let Some(id) = origen.get("request_id").and_then(Value::as_str) {
            return id.to_string();
        }
    }
    fila.ticket.clone().unwrap_or_default()
}

fn receipt_line(valor: Value) -> String {
    valor
        .get("cierre-pendiente")
        .and_then(|p| p.get("motivo"))
        .and_then(Value::as_str)
        .map(|m| format!("cierre pendiente: {m}"))
        .or_else(|| {
            valor
                .get("constancia")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default()
}

/// One claimed merge row.
pub fn fusion(tool: &Path, disco: Disco, gestion: &Path, fila: &Entrada) -> RowOutcome {
    fusion_con(&relay_git::github::GhCli, tool, disco, gestion, fila)
}

/// [`fusion`] over an injected forge (production: `gh`; tests: a double).
fn fusion_con(
    forge: &dyn relay_core::GitHub,
    tool: &Path,
    disco: Disco,
    gestion: &Path,
    fila: &Entrada,
) -> RowOutcome {
    let (root, pr, head) = match (
        root_of(fila),
        fila.pr,
        fila.head.clone().filter(|h| !h.is_empty()),
    ) {
        (Some(root), Some(pr), Some(head)) => (root, pr, head),
        _ => return RowOutcome::Error("merge row without root, pr or head".to_string()),
    };
    let project = project_of(fila);
    // A PR merged or closed outside the queue owes no gate; running it
    // would push an empty merge onto main. A merged PR still owes its
    // close, and this row is its queue turn: the same close the push
    // path runs, without a gate.
    if let Some(outside) = outside_queue(forge, &project, pr) {
        return match outside {
            OutsideQueue::Merged(merge) => {
                // A hand merge lives on the forge first: its commit may
                // not exist in this repo yet, and the one close reads it
                // in `origin/main`. Bring main over before closing.
                if let Err(e) = traer_main(&GitCli, &project) {
                    return fetch_outcome(&e.to_string());
                }
                match close_after_merge(fila, &root, pr, &merge) {
                    Ok(detalle) => RowOutcome::Ok(if detalle.is_empty() {
                        format!("F {merge} (PR #{pr} mergeada fuera de la cola)")
                    } else {
                        detalle
                    }),
                    Err(e) => RowOutcome::Error(first_line(&e)),
                }
            }
            OutsideQueue::Closed(detalle) => RowOutcome::Replaced(detalle),
        };
    }
    let place = Place {
        project: project.clone(),
        gestion: gestion.to_path_buf(),
        root: root.clone(),
        tool: tool.to_path_buf(),
        disco,
    };
    // Taking the row asks the same merge veto before any gate work: a
    // returned order withdraws its row here (`reemplazado`, never a red),
    // instead of running its suite and only stopping at the push.
    if let Some(detalle) = place.veto(pr, &fila.id) {
        return RowOutcome::Replaced(first_line(&detalle));
    }
    let base = match text_of(fila, "base").filter(|b| !b.is_empty()) {
        Some(base) => base,
        None => match traer_main(&GitCli, &project) {
            Ok(sha) => sha.as_str().to_string(),
            Err(e) => return fetch_outcome(&e.to_string()),
        },
    };
    // MERGE-ESPERA-CI: before spending the gate, the required forge
    // checks of this exact head decide — the same function the batch
    // admission consults. A waiting row spends nothing and holds no
    // turn; a red check returns the PR like a merge red; an inherited
    // red or an expired wait continues with its motive on the row.
    let ahora = relay_core::entorno::epoch_now();
    let desde = fila.resto.get("ci_espera_desde").and_then(Value::as_f64);
    let decision = decidir_ci(forge, &project, &head, &base, desde, ahora);
    anotar_ci(&place, fila, &decision, ahora);
    let mut nota_ci: Option<String> = None;
    match &decision {
        relay_git::github::chequeos::DecisionCi::Rojo { .. } => {
            let _ = typed_verdict(&root, pr, &head, false);
            return RowOutcome::Red(first_line(&decision.motivo().unwrap_or_default()));
        }
        relay_git::github::chequeos::DecisionCi::Esperando { .. }
        | relay_git::github::chequeos::DecisionCi::ForjaSinRespuesta { .. } => {
            return RowOutcome::Waiting(first_line(&decision.motivo().unwrap_or_default()));
        }
        relay_git::github::chequeos::DecisionCi::Heredado { .. }
        | relay_git::github::chequeos::DecisionCi::Vencido { .. }
        | relay_git::github::chequeos::DecisionCi::ForjaSinRespuestaVencida { .. } => {
            nota_ci = decision.motivo();
        }
        relay_git::github::chequeos::DecisionCi::SinClave
        | relay_git::github::chequeos::DecisionCi::Verde => {}
    }
    let mundo = MergeWorld {
        place,
        numero: pr,
        fila: fila.id.clone(),
        candados_ok: text_of(fila, "candados_ok"),
        espera_s: fila
            .resto
            .get("espera_s")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
    };
    let vista = relay_git::fusion::VistaPr::default();
    let paso = relay_engine_merge::merge_cadena::Paso {
        project: &project,
        gestion,
        numero: pr,
        head: &head,
        vista: &vista,
    };
    let pushed = match relay_engine_merge::merge_cadena::fusionar(&GitCli, &paso, base, &mundo) {
        Ok(relay_engine_merge::merge_cadena::Fin::Empujado(f)) => f,
        Ok(relay_engine_merge::merge_cadena::Fin::Rojo(detalle)) => {
            let _ = typed_verdict(&root, pr, &head, false);
            return RowOutcome::Red(first_line(&detalle));
        }
        Ok(relay_engine_merge::merge_cadena::Fin::Tope(detalle)) => {
            return RowOutcome::Interrupted(first_line(&detalle));
        }
        Ok(relay_engine_merge::merge_cadena::Fin::DiscoBajo {
            detalle,
            libre_gb,
            min_gb,
        }) => {
            anotar_disco(gestion, &fila.id, libre_gb, min_gb);
            return RowOutcome::DiscoBajo {
                detalle: first_line(&detalle),
                libre_gb,
                min_gb,
            };
        }
        Ok(relay_engine_merge::merge_cadena::Fin::Conflicto(detalle)) => {
            // A text conflict with main is a merge verdict too. Without
            // it the order stayed `EnColaMerge`: no signature, no
            // re-registration and no requeue moved it again. Red returns
            // it to the PM, who rebases with `reubicar` and registers anew.
            let _ = typed_verdict(&root, pr, &head, false);
            return RowOutcome::Error(first_line(&detalle));
        }
        Err(relay_engine_merge::merge_cadena::ChainError::Replaced(detalle)) => {
            return RowOutcome::Replaced(first_line(&detalle));
        }
        // Fetch failures from inside the chain classify like the base
        // fetch above; anything else is infrastructure too: nothing was
        // pushed and the PR is not returned, so its row is retried.
        Err(relay_engine_merge::merge_cadena::ChainError::Fetch(detalle)) => {
            return fetch_outcome(&detalle);
        }
        Err(relay_engine_merge::merge_cadena::ChainError::Other(detalle)) => {
            return RowOutcome::Interrupted(first_line(&detalle));
        }
    };
    // The cohort takes the verdict as an event; a legacy tree reports
    // zero takers and the red notice below still goes out once.
    let _ = typed_verdict(&root, pr, &head, true);
    match close_after_merge(fila, &root, pr, &pushed) {
        Ok(detalle) => {
            // The merge is confirmed and closed here; the skill advance
            // runs after the row closes (see `ejecutar_una` in the CLI),
            // never inside the lane. A merge never lands silently; the
            // fusion names the run when the close leaves no record of
            // its own.
            RowOutcome::Ok(match (nota_ci, detalle.is_empty()) {
                (Some(nota), true) => format!("{nota}; F {pushed}"),
                (Some(nota), false) => format!("{nota}; {detalle}"),
                (None, true) => format!("F {pushed}"),
                (None, false) => detalle,
            })
        }
        Err(e) => RowOutcome::Error(first_line(&e)),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    #[test]
    fn row_outcome_names_the_queue_states() {
        assert_eq!(RowOutcome::Ok("d".into()).row(), ("ok".into(), "d".into()));
        assert_eq!(
            RowOutcome::Red("d".into()).row(),
            ("rojo".into(), "d".into())
        );
        assert_eq!(
            RowOutcome::Interrupted("d".into()).row(),
            ("interrumpido".into(), "d".into())
        );
        assert_eq!(
            RowOutcome::Replaced("d".into()).row(),
            ("reemplazado".into(), "d".into())
        );
        assert_eq!(
            RowOutcome::Error("d".into()).row(),
            ("error".into(), "d".into())
        );
        assert_eq!(
            RowOutcome::Waiting("d".into()).row(),
            ("esperando-ci".into(), "d".into())
        );
        assert_eq!(
            RowOutcome::DiscoBajo {
                detalle: "d".into(),
                libre_gb: 5.0,
                min_gb: 20.0,
            }
            .row(),
            ("esperando-disco".into(), "d".into())
        );
    }

    #[test]
    fn a_fetch_failure_is_interrupted_with_its_motive() {
        let creds = "git fetch origin main: fatal: could not read Username for 'https://example.invalid': terminal prompts disabled\nsecond line";
        assert_eq!(
            fetch_outcome(creds).row(),
            (
                "interrumpido".into(),
                format!(
                    "{FETCH_SIN_CREDENCIALES}: git fetch origin main: fatal: could not read Username for 'https://example.invalid': terminal prompts disabled"
                )
            )
        );
        let transient = "git fetch origin main: fatal: unable to access 'https://example.invalid/': Could not resolve host\nsecond line";
        assert_eq!(
            fetch_outcome(transient).row(),
            (
                "interrumpido".into(),
                "fetch transitorio, reintento con espera: git fetch origin main: fatal: unable to access 'https://example.invalid/': Could not resolve host".into()
            )
        );
    }

    #[test]
    fn a_pr_outside_the_queue_needs_no_gate() {
        use relay_core::ids::Sha;
        use relay_git::github::pulls::Vista;
        let head = Sha::nuevo("a".repeat(40)).unwrap();
        let vista = |abierta: bool, mergeada: bool, merge: Option<String>| Vista {
            head: head.clone(),
            abierta,
            mergeada,
            merge,
        };
        // Merged: the row's turn runs the one close on the merge commit.
        let merge = "b".repeat(40);
        assert_eq!(
            classify_outside(1599, &vista(false, true, Some(merge.clone()))),
            Some(OutsideQueue::Merged(merge))
        );
        // Merged without a readable merge sha: no gate, no close either.
        assert!(matches!(
            classify_outside(1599, &vista(false, true, None)),
            Some(OutsideQueue::Closed(d)) if d.contains("mergeada sin sha")
        ));
        // Closed without merge: nothing to gate; the reconciler discards it.
        assert!(matches!(
            classify_outside(1599, &vista(false, false, None)),
            Some(OutsideQueue::Closed(d)) if d.contains("PR #1599")
        ));
        // Open: the chain runs its gate.
        assert_eq!(classify_outside(1599, &vista(true, false, None)), None);
    }

    /// A project with `[merge_ci]` requiring `demo-ci`, one PR branch and
    /// its queued merge row in the cola file.
    struct MundoCi {
        _tmp: tempfile::TempDir,
        project: PathBuf,
        gestion: PathBuf,
        base: String,
        head: String,
        fila: Entrada,
    }

    fn mundo_ci() -> MundoCi {
        use relay_core::testkit::git;
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("app");
        let gestion = tmp.path().join("gestion");
        let root = gestion.join("inbox");
        std::fs::create_dir_all(root.join(".lanzar")).unwrap();
        git::init(&project, "f.txt", "base\n").unwrap();
        std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
        let base = git::commit_file(
            &project,
            ".agent-relay/proyecto.toml",
            "gate = [\"true\"]\n[merge_ci]\nchecks = [\"demo-ci\"]\nwait_min = 45\n",
            "config",
        )
        .unwrap();
        relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
        git::branch(&project, "pr-8").unwrap();
        let head = git::commit_file(&project, "8.txt", "x\n", "change").unwrap();
        git::checkout(&project, "main").unwrap();
        let fila: Entrada = serde_json::from_value(serde_json::json!({
            "id": "G-8", "seq": 8, "tipo": "merge", "pr": 8, "head": head,
            "estado": "corriendo", "encolado_ts": 1.0,
            "project": project, "root": root, "base": base,
            "origen": {"request_id": "T-8", "pr": 8},
        }))
        .unwrap();
        cola_io::con_bloqueo(&gestion, || {
            cola_io::escribir(&gestion, std::slice::from_ref(&fila))
        })
        .unwrap();
        MundoCi {
            _tmp: tmp,
            project,
            gestion,
            base,
            head,
            fila,
        }
    }

    fn forja_ci(
        mundo: &MundoCi,
        en_head: Value,
        en_main: Value,
    ) -> relay_core::testkit::github::FakeGitHub {
        let mut forge =
            relay_core::testkit::github::FakeGitHub::default().with("repo view", Ok("o/a"));
        for (sha, runs) in [(&mundo.head, en_head), (&mundo.base, en_main)] {
            forge.responses.insert(
                format!("api repos/o/a/commits/{sha}/check-runs?per_page=100"),
                Ok(serde_json::json!({"check_runs": runs}).to_string()),
            );
        }
        forge
    }

    fn corrida_ci(estado: &str, conclusion: Option<&str>) -> Value {
        serde_json::json!({
            "name": "demo-ci", "status": estado, "conclusion": conclusion,
            "html_url": "https://forge.example/runs/demo-ci",
            "started_at": "2026-12-23T00:00:00Z",
        })
    }

    fn main_queda_en(mundo: &MundoCi, esperado: &str) {
        let salida = std::process::Command::new("git")
            .args(["-C", mundo.project.to_str().unwrap(), "rev-parse", "main"])
            .output()
            .unwrap();
        assert!(salida.status.success());
        assert_eq!(
            String::from_utf8_lossy(&salida.stdout).trim(),
            esperado,
            "el gate no se gastó: main no se movió"
        );
    }

    #[test]
    fn un_chequeo_corriendo_espera_sin_gastar_el_gate() {
        let mundo = mundo_ci();
        let forge = forja_ci(
            &mundo,
            serde_json::json!([corrida_ci("in_progress", None)]),
            serde_json::json!([]),
        );
        let salida = fusion_con(
            &forge,
            &mundo.project,
            Disco::default(),
            &mundo.gestion,
            &mundo.fila,
        );
        assert!(
            matches!(&salida, RowOutcome::Waiting(d) if d.contains("demo-ci")),
            "{salida:?}"
        );
        let fila = cola_io::leer(&mundo.gestion)
            .unwrap()
            .into_iter()
            .find(|f| f.id == "G-8")
            .unwrap();
        assert_eq!(
            fila.resto.get("ci_espera").and_then(Value::as_str),
            Some("demo-ci")
        );
        assert!(fila
            .resto
            .get("ci_espera_desde")
            .and_then(Value::as_f64)
            .is_some());
        main_queda_en(&mundo, &mundo.base);
    }

    #[test]
    fn un_chequeo_rojo_vuelve_como_rojo_de_merge() {
        let mundo = mundo_ci();
        let forge = forja_ci(
            &mundo,
            serde_json::json!([corrida_ci("completed", Some("failure"))]),
            serde_json::json!([corrida_ci("completed", Some("success"))]),
        );
        let salida = fusion_con(
            &forge,
            &mundo.project,
            Disco::default(),
            &mundo.gestion,
            &mundo.fila,
        );
        assert!(
            matches!(&salida, RowOutcome::Red(d) if d.contains("demo-ci") && d.contains("runs/demo-ci")),
            "{salida:?}"
        );
        main_queda_en(&mundo, &mundo.base);
    }

    #[test]
    fn un_chequeo_rojo_limpia_la_espera_de_la_fila() {
        let mut mundo = mundo_ci();
        mundo
            .fila
            .resto
            .insert("ci_espera".into(), serde_json::json!("demo-ci"));
        mundo
            .fila
            .resto
            .insert("ci_espera_desde".into(), serde_json::json!(1.0));
        cola_io::con_bloqueo(&mundo.gestion, || {
            cola_io::escribir(&mundo.gestion, std::slice::from_ref(&mundo.fila))
        })
        .unwrap();
        let forge = forja_ci(
            &mundo,
            serde_json::json!([corrida_ci("completed", Some("failure"))]),
            serde_json::json!([corrida_ci("completed", Some("success"))]),
        );
        let salida = fusion_con(
            &forge,
            &mundo.project,
            Disco::default(),
            &mundo.gestion,
            &mundo.fila,
        );
        assert!(
            matches!(&salida, RowOutcome::Red(d) if d.contains("demo-ci")),
            "{salida:?}"
        );
        let fila = cola_io::leer(&mundo.gestion)
            .unwrap()
            .into_iter()
            .find(|f| f.id == "G-8")
            .unwrap();
        assert_eq!(
            fila.resto.get("ci_espera").and_then(Value::as_str),
            None,
            "la fila ya no espera un chequeo rojo"
        );
        assert_eq!(
            fila.resto.get("ci_espera_desde").and_then(Value::as_f64),
            None
        );
        main_queda_en(&mundo, &mundo.base);
    }
}
