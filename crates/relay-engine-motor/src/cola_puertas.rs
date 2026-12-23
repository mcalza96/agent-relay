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
#[derive(Debug, PartialEq, Eq)]
pub enum RowOutcome {
    Ok(String),
    Red(String),
    Interrupted(String),
    Replaced(String),
    Error(String),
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
fn outside_queue(project: &Path, pr: u64) -> Option<OutsideQueue> {
    let repo = project.to_str()?;
    let view = relay_git::github::pulls::vista(&relay_git::github::GhCli, repo, pr).ok()?;
    classify_outside(pr, &view)
}

/// Where a merge runs: the project, its management and the skill tree
/// the gate runs under. The single and the batch world share every
/// effect through it (full-suite gate, live head, veto, row fields).
pub struct Place {
    pub project: PathBuf,
    pub gestion: PathBuf,
    pub root: PathBuf,
    pub tool: PathBuf,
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
        let Value::Object(campos) = campos else {
            return;
        };
        let _ = cola_io::con_bloqueo(&self.gestion, || {
            let mut filas = cola_io::leer(&self.gestion)?;
            for f in filas.iter_mut().filter(|f| f.id == fila) {
                f.resto.extend(campos.clone());
            }
            cola_io::escribir(&self.gestion, &filas)
        });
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
pub fn fusion(tool: &Path, gestion: &Path, fila: &Entrada) -> RowOutcome {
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
    if let Some(outside) = outside_queue(&project, pr) {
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
            RowOutcome::Ok(if detalle.is_empty() {
                format!("F {pushed}")
            } else {
                detalle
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
}
