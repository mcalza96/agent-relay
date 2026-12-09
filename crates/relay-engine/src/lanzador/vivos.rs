//! Live devs of an inbox for the machine quota (RUST-91A-LANZADOR L2c):
//! ports `records.vivos_en` over [`crate::vida`].

use std::path::Path;

use serde_json::Value;

use super::cuota::registros;
use super::tick::qdir;
use crate::vida::{estado, vida, Estado, Observado};
use crate::vida_lecturas::{en_cola, en_gate, firmado, procesados};

/// The launch-log entries whose life counts for the quota, plus the claims
/// not logged yet. `corriendo` is the harness answer for one entry
/// (`None` when it cannot observe: fail-closed, it counts).
pub fn vivos_en(root: &Path, corriendo: &dyn Fn(&Value) -> Option<bool>) -> Vec<Value> {
    let log = registros(root);
    let mut vivos = con_vida(root, &log, corriendo, true);
    let ids: Vec<&str> = log
        .iter()
        .filter_map(|e| e.get("id").and_then(Value::as_str))
        .collect();
    if let Ok(dir) = std::fs::read_dir(qdir(root)) {
        let mut reclamos: Vec<_> = dir
            .filter_map(Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .filter_map(|n| n.strip_suffix(".json.claim").map(str::to_string))
            .filter(|pid| !ids.contains(&pid.as_str()))
            .collect();
        reclamos.sort();
        for pid in reclamos {
            if let Some(v) = std::fs::read_to_string(qdir(root).join(format!("{pid}.json.claim")))
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
            {
                vivos.push(v);
            }
        }
    }
    vivos
}

/// The `log` entries whose life counts (`vivo_para(estado, cupo)`): with
/// `cupo` an unknown life counts too.
pub fn con_vida(
    root: &Path,
    log: &[Value],
    corriendo: &dyn Fn(&Value) -> Option<bool>,
    cupo: bool,
) -> Vec<Value> {
    let gestion = root.parent().unwrap_or(root).to_path_buf();
    let base = relay_log::conectar(&relay_log::ruta_db(root)).ok();
    let hechos = procesados(root);
    log.iter()
        .filter(|e| {
            let campo = |k: &str| e.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
            let (pid, ticket) = (campo("id"), campo("ticket"));
            let recibo = match (
                &base,
                pid.and_then(|p| relay_core::ids::PedidoId::nuevo(p).ok()),
            ) {
                (Some(b), Some(id)) => relay_log::mostrar_recibo(b, root, &id).ok().flatten(),
                _ => None,
            };
            let o = Observado {
                recibo: recibo.as_ref(),
                en_cola: &|| en_cola(root, pid, ticket),
                lanzado: &|| true,
                en_gate: &|| en_gate(&gestion, pid, ticket),
                procesado: &|s| hechos.contains(s),
                firmado: &|pr| firmado(&gestion, pr),
                corriendo: &|| corriendo(e),
                nacio_muerta: &|| false,
            };
            let (est, visto) = estado(e, &o);
            cuenta(est, visto, cupo, &|| en_gate(&gestion, pid, ticket))
        })
        .cloned()
        .collect()
}

/// Whether one request holds a slot. An `en_gate` receipt holds one only
/// while its gate row runs or waits: a green gate leaves the receipt
/// `en_gate` until it is signed, and that wait runs nothing (the panel
/// already counts so, #1414). Before, two finished gates kept 2 of the 4
/// slots of the fair share and a queued request waited (2026-12-09).
fn cuenta(est: Estado, visto: bool, cupo: bool, gate_vivo: &dyn Fn() -> bool) -> bool {
    if visto && est == Estado::EnGate && !gate_vivo() {
        return false;
    }
    vida(est, visto).cuenta(cupo)
}

/// The opencode answer for the quota (`activas`): busy runs; a session the
/// store has no row for runs while it has a title and the reap did not
/// process it.
#[must_use]
pub fn corriendo_opencode(
    observar: &dyn relay_harness::sesion::ObservarSesion,
    procesado: &dyn Fn(&str) -> bool,
    entry: &Value,
) -> Option<bool> {
    use relay_harness::sesion::Estado as S;
    let sid = entry
        .get("session")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?;
    match observar.estado(sid).ok()? {
        S::Ocupada => Some(true),
        S::Inactiva => Some(false),
        S::Muerta => Some(entry.get("title").is_some_and(|t| !t.is_null()) && !procesado(sid)),
    }
}

#[cfg(test)]
mod tests_cuenta {
    use super::cuenta;
    use crate::vida::Estado;

    #[test]
    fn an_en_gate_receipt_holds_a_slot_only_while_its_gate_runs() {
        assert!(cuenta(Estado::EnGate, true, true, &|| true));
        assert!(!cuenta(Estado::EnGate, true, true, &|| false));
        assert!(cuenta(Estado::Lanzado, true, true, &|| false));
        assert!(
            cuenta(Estado::EnGate, false, true, &|| false),
            "unknown life counts"
        );
    }
}
