#![forbid(unsafe_code)]
//! RUST-65 C: the motor rules (`registrar`, `resume`, …), port
//! of `worktree/engine_{register,resume}.py`. Every outside read or
//! write goes through [`Mundo`], so the decisions are testable with doubles.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::avanzar::Falla;

mod cierre_entrega;
mod pr_quieta;
mod reanudar;
mod registrar;
mod stuck;

pub use self::cierre_entrega::CierreEntrega;
pub use self::pr_quieta::PrQuieta;
pub(crate) use self::reanudar::resolver_encargo;
pub use self::reanudar::Reanudar;
pub use self::registrar::{
    epoch, merge_del_dueno, Registrar, MARCA_FIRMA_GITHUB, MARCA_RECHAZO_GITHUB, MARCA_REGISTRO,
};
pub use self::stuck::Stuck;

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
    /// `intento_tope_s` of the project: the hard cap of one live attempt
    /// without real progress (DEV-VIDA-INTENTO point 4). Default: the
    /// config default (doubles that do not care).
    fn tope_intento_s(&self, proyecto: &str) -> f64 {
        let _ = proyecto;
        relay_config::topes::Topes::default().intento_tope_s
    }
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
    /// Rows of the signature `Approved` events (FUENTE-UNICA-S6; the legacy
    /// `.sesiones/aprobaciones.jsonl` rows as fallback).
    fn firmas(&self) -> Vec<Value>;
    /// Rows of the project's gate book (the recorded gate events); `None` when unreadable.
    fn filas_gate(&self, proyecto: &str) -> Option<Vec<Value>>;
    /// Tree the merge of `head` with today's main would give.
    fn arbol_de_main(&self, proyecto: &str, head: &str) -> Option<String>;
    /// Whether `commit` is already contained in `head` (ancestor of it, or
    /// equal): a delivered commit the PR head already carries needs no new
    /// push. `Err` when git cannot tell — the caller fails closed and
    /// pushes nothing on a guess. Default: untellable in this world.
    fn commit_contained_in(&self, proyecto: &str, commit: &str, head: &str) -> Result<bool, Falla> {
        let _ = (proyecto, commit, head);
        Err(Falla::Error("no ancestry check in this world".into()))
    }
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
    /// Closes the PR once through the forge seam: `Ok(false)` when the forge
    /// already had it merged or closed (nothing called, nothing commented).
    /// Production wires `relay_git::retirar_pr`; doubles decide directly.
    fn retirar_pr(&mut self, proyecto: &str, pr: u64, comentario: &str) -> Result<bool, String> {
        self.cerrar_pr(proyecto, pr, comentario).map(|()| true)
    }
    /// Does the request's worktree hold work on disk — commits past its
    /// base neither pushed nor integrated, or uncommitted changes
    /// (DEV-MUERTO-PRONTO)? Only the stuck sweep asks, only for a dead
    /// `lanzado` past the grace. Default: no work (doubles decide; the
    /// production world computes it through `recursos`).
    fn trabajo_en_disco(&self, entry: &Value, datos: &Value) -> bool {
        let _ = (entry, datos);
        false
    }
    /// Recent signs of life beyond the harness session
    /// (VIGIA-SIN-FALSO-CAIDO): a fresh commit on the request's branch, a
    /// live `entregar` process for the pedido, or recent worktree writes.
    /// Only the stuck sweep asks, only for a `lanzado` it would otherwise
    /// sweep as a dead dev. Default: no signs (doubles decide; the
    /// production world probes git, the process table and the worktree
    /// through `recursos`).
    fn recent_activity(&self, entry: &Value, datos: &Value) -> bool {
        let _ = (entry, datos);
        false
    }
    /// Live work of the dev beyond its harness session (DEV-CAIDO-SE-REANUDA
    /// review): a real `entregar` of the pedido in flight
    /// (`recursos::delivery_in_flight`) or a live process of the dev's own
    /// turn under its worktree (`recursos::trabajo_suelto_con`). Only the
    /// stuck sweep asks, only for a dead `lanzado` whose session already
    /// spent its one cut resume: such live work keeps the receipt even
    /// though recent writes and a recent commit no longer do. Default: no
    /// live work (doubles decide; the production world probes the process
    /// table through `recursos`).
    fn trabajo_vivo(&self, entry: &Value, datos: &Value) -> bool {
        let _ = (entry, datos);
        false
    }
    /// Deaths already recorded for (`ticket`, `causa`) in the event store:
    /// the automatic-retry counter the stuck sweep reads before relaunching
    /// a dead dev (production counts the store's `sin_entrega` receipts;
    /// doubles decide). Default: none spent.
    fn reintentos_auto(&self, _ticket: &str, _causa: &str) -> u32 {
        0
    }
    /// Whether the request's dev lives idle between turns
    /// (DEV-VIDA-INTENTO point 2): `None` when it does not live
    /// ([`crate::reacciones::viveza_de`] is not `Viva`), `Some(true)` when
    /// its harness reports the turn closed ([`crate::reacciones::ociosa`]),
    /// `Some(false)` in a turn or when the turn is not observable. Default:
    /// no live dev (doubles decide).
    fn dev_ocioso(&self, datos: &Value) -> Option<bool> {
        let _ = datos;
        None
    }
    /// `cierre_entrega_s` of the project: the grace after a delivery.
    fn tope_cierre_s(&self, proyecto: &str) -> f64 {
        let _ = proyecto;
        relay_config::topes::Topes::default().cierre_entrega_s
    }
    /// Stops the request's dev through the one stop door
    /// (`detencion::detener`); `Err` carries why no exit was proven.
    /// Default: no door in this world.
    fn detener_dev(&self, id: &str, datos: &Value) -> Result<(), String> {
        let _ = (id, datos);
        Err("sin puerta de detención en este mundo".to_string())
    }
    /// Quiet-PR tope of the project, in seconds (PR-QUIETA).
    fn tope_quieta_s(&self, proyecto: &str) -> f64 {
        let _ = proyecto;
        relay_engine_base::pr_quieta::tope_s(relay_engine_base::pr_quieta::DEFAULT_QUIETA_MIN)
    }
    /// The signature wait of `head` at PR `pr` (REVISION-ANTES-DE-FIRMA):
    /// the same reader `aprobar` and the signature request use, at the
    /// pass clock `ahora`. `None` without a configured round or without a
    /// registration to count from (no wait to make).
    fn espera_firma(
        &self,
        proyecto: &str,
        pr: u64,
        head: &str,
        ahora: f64,
    ) -> Option<crate::revisores::EsperaPr> {
        let _ = (proyecto, pr, head, ahora);
        None
    }
    /// The gate judged `head` of the PR red (a gate event row).
    fn gate_rojo(&self, proyecto: &str, pr: u64, head: &str) -> bool {
        let _ = (proyecto, pr, head);
        false
    }
    /// The gate queue holds a live merge row (encolado, corriendo, espera)
    /// for `head` of the PR.
    fn merge_en_cola(&self, proyecto: &str, pr: u64, head: &str) -> bool {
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
/// the launch is skipped, but the tick's lanes are still reconciled: the
/// lens verdicts already on disk are recorded and the signature request
/// goes out on every pass, not only when a dev launches (2026-12-21: with
/// the dev quota full, three written verdicts waited eleven minutes).
/// `vista` keeps one line per exhausted harness.
pub fn lanzar_tick(
    tick: &mut impl crate::lanzador::uno::Tick,
    filas: &[crate::lanzables::Fila],
    vista: &mut BTreeSet<String>,
    pendiente: bool,
) -> crate::lanzador::uno::Resultado {
    if lanzar_first(filas).is_none() && !pendiente {
        tick.acquire();
        tick.candado_maquina();
        tick.reconciliar();
        tick.soltar_maquina();
        tick.soltar();
        return crate::lanzador::uno::Resultado::Vacio;
    }
    // Every order the event released launches in this pass, one at a time:
    // each `uno_excluding` re-reads the machine quota, so the cap still bounds it.
    // A failed launch does not stop the pass: the shared drain moves on
    // to the next request (without retrying the failed one here) and the
    // result still reports the failure.
    crate::lanzador::uno::drain(tick, vista, &mut || {}).resultado()
}
