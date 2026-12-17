#![forbid(unsafe_code)]
//! RUST-65 C: the three motor rules (`integrar`, `registrar`, `resume`), port
//! of `worktree/engine_{integrate,register,resume}.py`. Every outside read or
//! write goes through [`Mundo`], so the decisions are testable with doubles.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

use crate::avanzar::Falla;

mod entrega_autorizada;
mod integrar;
mod pr_quieta;
mod reanudar;
mod registrar;
// El ticket pide el archivo `reglas/reglas.rs`; el lint se permite solo aquí.
#[allow(clippy::module_inception)]
mod reglas;
mod stuck;

pub use self::entrega_autorizada::EntregaAutorizada;
pub use self::integrar::Integrar;
pub use self::pr_quieta::PrQuieta;
pub use self::reanudar::Reanudar;
pub use self::registrar::{
    epoch, merge_del_dueno, pr_propia, Registrar, MARCA_FIRMA_GITHUB, MARCA_RECHAZO_GITHUB,
    MARCA_REGISTRO, PREFIJO_LOTE,
};
pub use self::reglas::{Reglas, RevisionReglas};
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
    /// The line record (event-store row since FUENTE-UNICA-S8), if any.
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
    /// Rows of the `Firmada` events (FUENTE-UNICA-S6; the legacy
    /// `.sesiones/aprobaciones.jsonl` rows as fallback).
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
