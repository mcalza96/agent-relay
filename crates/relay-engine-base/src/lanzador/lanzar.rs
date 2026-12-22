//! One request's launch (RUST-91A-LANZADOR L3): ports the control flow of
//! `launch._launch_entry`. Before the CLI starts a failure blocks the
//! request, except a transient preparation failure (a git fetch the network
//! did not answer), which returns to the queue behind the retry deadline
//! with no notice; after it, without a session id, the adapter's typed cause
//! decides (LANZAMIENTO-SIN-DEV): the service down waits and retries, a dev
//! failure returns to the queue or holds the claim uncertain after the
//! bound, so nobody launches a duplicate; a quota refusal returns the
//! request to the queue and pauses the harness.

use relay_core::evento::CausaCaida;
use serde_json::{json, Value};

/// How the CLI attempt ended without a session id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FallaCli {
    /// The harness refused for quota; `reanudar` is its retry hint.
    Cuota {
        harness: String,
        reanudar: Option<String>,
    },
    /// The harness adapter reported why there is no usable session
    /// (LANZAMIENTO-SIN-DEV): typed cause, literal detail and, when the CLI
    /// opened one before dying, its session.
    SinSesion {
        causa: CausaCaida,
        detalle: String,
        sesion: Option<String>,
    },
    /// The launch could not build its command: no process ran.
    Otra(String),
}

/// What the launch does to the world, one method per effect.
pub trait Mundo {
    /// `reusar_rama` then `prepare`: the worktree marker.
    fn preparar(&mut self, entry: &Value) -> Result<Value, String>;
    /// Writes the claimed request (phase change).
    fn escribir(&mut self, entry: &Value) -> Result<(), String>;
    /// Starts the CLI with `prompt`, returning its session id.
    fn arrancar(&mut self, entry: &Value, prompt: &str) -> Result<String, FallaCli>;
    /// The session id the harness store has for this request (fallback).
    fn sesion_recuperada(&mut self, entry: &Value) -> Option<String>;
    /// Records the session (log, sessions file, `lanzado` receipt).
    fn registrar(&mut self, entry: &Value, sid: &str) -> Result<(), String>;
    /// The session a concurrent launcher already recorded for this request.
    fn registrada(&mut self, id: &str) -> Option<String>;
    /// Claim → `suffix` (`.json` back to the queue, `.blocked`) as a
    /// transition: the destination row + file land through the single
    /// writer and the claim file is retired (FUENTE-UNICA-R5).
    fn mover(&mut self, entry: &mut Value, sufijo: &str) -> Result<(), String>;
    fn pausar_harness(&mut self, harness: &str, reanudar: Option<&str>);
    /// The CLI produced no usable session, for the adapter's typed `causa`:
    /// return the request to the queue, or record the opened `sesion` and
    /// land it `Caido` with that cause. A service failure waits and retries
    /// with one notice instead of burning the attempt.
    fn sin_sesion(
        &mut self,
        entry: &mut Value,
        causa: CausaCaida,
        detalle: &str,
        sesion: Option<&str>,
    );
    fn avisar(&mut self, entry: &Value, msg: &str);
    fn omitir_tick(&mut self, motivo: &str);
    /// The dev prompt for the prepared entry.
    fn prompt(&mut self, entry: &Value) -> String;
    /// Preparation failed before the CLI for a transient reason (a git
    /// fetch the network did not answer): put the entry back in the queue
    /// behind the retry deadline and say nothing. `true` when handled; the
    /// caller then skips the blocked notice. Default: not handled, so the
    /// refusal blocks the request as before.
    fn reintentar_preparacion(&mut self, _entry: &mut Value, _error: &str) -> bool {
        false
    }
}

fn poner(entry: &mut Value, pares: &[(&str, Value)]) {
    if let Some(m) = entry.as_object_mut() {
        for (k, v) in pares {
            m.insert((*k).to_string(), v.clone());
        }
    }
}

fn id(entry: &Value) -> String {
    entry
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// The session id, or `None` when nothing was launched (blocked, returned
/// to the queue or uncertain).
pub fn lanzar(m: &mut impl Mundo, entry: &mut Value, ahora: i64) -> Option<String> {
    // Before the CLI: any refusal blocks the request.
    let antes = (|| -> Result<String, String> {
        let marca = m.preparar(entry)?;
        if let (Some(e), Some(d)) = (entry.as_object_mut(), marca.as_object()) {
            for (k, v) in d {
                e.insert(k.clone(), v.clone());
            }
        }
        poner(
            entry,
            &[("isolation", json!(1)), ("fase", json!("preparado"))],
        );
        m.escribir(entry)?;
        let prompt = m.prompt(entry);
        poner(
            entry,
            &[("fase", json!("cli")), ("cli_desde", json!(ahora))],
        );
        m.escribir(entry)?;
        Ok(prompt)
    })();
    let prompt = match antes {
        Ok(p) => p,
        Err(e) => {
            // A fetch the network did not answer is not the request's
            // defect: it goes back to the queue behind the retry deadline
            // (growing wait) and nobody is told; only a preparation that
            // keeps failing past the bound ever reaches a human.
            if m.reintentar_preparacion(entry, &e) {
                return None;
            }
            poner(entry, &[("status", json!("blocked")), ("error", json!(e))]);
            let _ = m.escribir(entry);
            let _ = m.mover(entry, ".blocked");
            m.avisar(entry, &format!("preparación rechazada antes del CLI: {e}. Revisa cualquier worktree conservado."));
            return None;
        }
    };
    let sid = match m.arrancar(entry, &prompt) {
        Ok(sid) => Ok(sid),
        Err(FallaCli::Cuota { harness, reanudar }) => {
            poner(
                entry,
                &[("status", json!("pending")), ("error", Value::Null)],
            );
            if let Some(o) = entry.as_object_mut() {
                o.remove("launcher_pid");
            }
            let _ = m.escribir(entry);
            let _ = m.mover(entry, ".json");
            m.pausar_harness(&harness, reanudar.as_deref());
            m.omitir_tick(&format!(
                "cuota {harness} agotada; pedido {} devuelto a la cola",
                id(entry)
            ));
            return None;
        }
        Err(FallaCli::SinSesion {
            causa,
            detalle,
            sesion,
        }) => {
            // The adapter already said why: decide with the cause, never
            // wait 600 s to infer it. A session recovered from the store
            // still counts (the CLI failed after opening it).
            if let Some(sid) = m
                .sesion_recuperada(entry)
                .or_else(|| sesion.clone())
                .filter(|s| !s.is_empty())
            {
                m.sin_sesion(entry, causa, &detalle, Some(&sid));
            } else {
                m.sin_sesion(entry, causa, &detalle, None);
            }
            return None;
        }
        Err(FallaCli::Otra(e)) => m.sesion_recuperada(entry).ok_or(e),
    };
    match sid.and_then(|s| m.registrar(entry, &s).map(|()| s)) {
        Ok(s) => Some(s),
        Err(e) => {
            if let Some(previa) = m.registrada(&id(entry)) {
                return Some(previa);
            }
            poner(
                entry,
                &[("status", json!("uncertain")), ("error", json!(e))],
            );
            let _ = m.escribir(entry);
            m.avisar(
                entry,
                &format!("inicio incierto, no reintentar automáticamente: {e}"),
            );
            None
        }
    }
}
