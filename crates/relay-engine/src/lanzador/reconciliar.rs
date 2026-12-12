//! Orphan claims (RUST-91A-LANZADOR L3): ports `reservas._reconciliar_reservas`.
//! A claim whose launcher died either finds its session (recorded now), goes
//! back to the queue (sure, retryable, expired) or stays uncertain with a
//! single notice. The rules are [`crate::ops`]'s `reserva.*`.

use super::cuota::registros;
use crate::ops::{accion_op, motivo_incierto_op, titulo_op, vencida_op};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Seconds a launch may sit in the CLI before its claim expires.
pub const LIMITE_CLI_S: f64 = 300.0;
/// Automatic returns to the queue before a claim stays uncertain.
pub const REINTENTOS_INICIO: u64 = 2;

/// What reconciling asks of the world.
pub trait Reconcilio {
    /// `(session, sure)`: the harness store's session for this claim;
    /// `sure` is false when the harness cannot look it up.
    fn respaldo(&mut self, entry: &Value) -> (Option<String>, bool);
    fn registrar(&mut self, entry: &Value, sid: &str) -> Result<(), String>;
    fn pid_vivo(&self, pid: u64) -> bool;
    fn escribir(&mut self, ruta: &Path, entry: &Value) -> Result<(), String>;
    /// `[aviso]` to the PM (class `resultado`).
    fn avisar_pm(&mut self, entry: &Value, texto: &str);
    /// The launch-error notice (`aviso::avisar`).
    fn avisar_error(&mut self, entry: &Value, msg: &str);
}

fn fase(e: &Value) -> String {
    e.get("fase")
        .and_then(Value::as_str)
        .filter(|f| !f.is_empty())
        .unwrap_or("desconocida")
        .to_string()
}

/// Runs over every claim of `root`, served from the table queue (fileless
/// claim rows included); `ahora` in epoch seconds.
pub fn reconciliar(r: &mut impl Reconcilio, root: &Path, ahora: f64) {
    let log = registros(root);
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root));
    let reclamos: Vec<(PathBuf, String, Value)> = relay_log::show_queue(base.as_ref(), root)
        .into_iter()
        .filter(|e| e.suffix == ".json.claim")
        .map(|e| (e.path, e.ts, e.data))
        .collect();
    for (ruta, ts, mut entry) in reclamos {
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let previa = log
            .iter()
            .filter(|e| e.get("id").and_then(Value::as_str) == Some(id.as_str()))
            .filter_map(|e| e.get("session").and_then(Value::as_str))
            .find(|s| !s.is_empty())
            .map(str::to_string);
        let (sid, seguro) = match previa {
            Some(s) => (Some(s), true),
            None => r.respaldo(&entry),
        };
        if let Some(sid) = sid.filter(|s| !s.is_empty()) {
            let _ = r.registrar(&entry, &sid);
            continue;
        }
        let status = entry.get("status").and_then(Value::as_str).unwrap_or("");
        let pid = entry.get("launcher_pid").and_then(Value::as_u64);
        if !(matches!(status, "launching" | "uncertain") && pid.is_some_and(|p| !r.pid_vivo(p))) {
            continue;
        }
        // The entry timestamp is the row `ts` (or the file mtime for a
        // file-only claim): the same clock the file walk read, in seconds.
        let mtime = crate::despertar_cuota::parsear_iso(&ts);
        let vencida = vencida_op(&json!({
            "cli_desde": entry.get("cli_desde"), "fase": entry.get("fase"),
            "mtime": mtime, "ahora": ahora, "limite": LIMITE_CLI_S,
        }))["vencida"]
            .clone();
        let intentos = entry.get("intentos").and_then(Value::as_u64).unwrap_or(0);
        let accion = accion_op(&json!({
            "seguro": seguro, "intentos": intentos,
            "maximos": REINTENTOS_INICIO, "vencida": vencida,
        }));
        let f = fase(&entry);
        let Some(m) = entry.as_object_mut() else {
            continue;
        };
        if accion["accion"] == "devolver" {
            for k in ["launcher_pid", "fase", "cli_desde"] {
                m.remove(k);
            }
            let n = intentos + 1;
            m.insert("status".into(), json!("pending"));
            m.insert("intentos".into(), json!(n));
            m.insert("error".into(), Value::Null);
            let t = titulo_op(&json!({"ticket": m.get("ticket"), "id": id, "intentos": n}));
            m.insert("title".into(), t["titulo"].clone());
            // Back to the queue as a transition: the single writer lands
            // the `.json` row + file, then the claim file is retired.
            let destino = PathBuf::from(ruta.to_string_lossy().trim_end_matches(".claim"));
            let _ = r.escribir(&destino, &entry);
            let _ = std::fs::remove_file(&ruta);
            let ticket = entry.get("ticket").and_then(Value::as_str).unwrap_or("");
            r.avisar_pm(
                &entry,
                &format!("[aviso] {ticket}: el lanzador murió en fase {f} sin sesión; el pedido vuelve a la cola (intento {n})"),
            );
        } else {
            let motivo = motivo_incierto_op(&json!({"fase": f}))["motivo"].clone();
            if m.get("error") == Some(&motivo) {
                continue;
            }
            m.insert("status".into(), json!("uncertain"));
            m.insert("error".into(), motivo);
            let _ = r.escribir(&ruta, &entry);
            r.avisar_error(
                &entry,
                &format!("inicio incierto en fase {f} tras caída; reserva retenida, requiere reconciliación"),
            );
        }
    }
}

/// `pid_vivo`: signal 0 answers (EPERM is alive, someone else's process).
#[must_use]
pub fn pid_vivo(pid: u64) -> bool {
    let Ok(raw) = i32::try_from(pid) else {
        return false;
    };
    matches!(
        nix::sys::signal::kill(nix::unistd::Pid::from_raw(raw), None),
        Ok(()) | Err(nix::errno::Errno::EPERM)
    )
}
