//! Orphan claims (RUST-91A-LANZADOR L3): ports `reservas._reconciliar_reservas`.
//! A claim whose launcher died either finds its session (recorded now), goes
//! back to the queue (sure, retryable, expired) or stays uncertain with a
//! single notice. The rules are [`crate::ops`]'s `reserva.*`.

use super::cuota::registros;
use super::tick::qdir;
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

/// Runs over every `.json.claim` of `root`; `ahora` in epoch seconds.
pub fn reconciliar(r: &mut impl Reconcilio, root: &Path, ahora: f64) {
    let log = registros(root);
    let mut reclamos: Vec<PathBuf> = std::fs::read_dir(qdir(root))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".json.claim"))
        .collect();
    reclamos.sort();
    for ruta in reclamos {
        let Some(mut entry) = std::fs::read_to_string(&ruta)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            continue;
        };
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
        let mtime = std::fs::metadata(&ruta)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64());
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
            let _ = r.escribir(&ruta, &entry);
            let destino = PathBuf::from(ruta.to_string_lossy().trim_end_matches(".claim"));
            let _ = std::fs::rename(&ruta, &destino);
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
