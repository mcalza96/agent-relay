//! Live requests of an inbox for the machine quota (RUST-91A-LANZADOR L2c):
//! ports `records.vivos_en` over [`relay_engine_base::vida`].

use std::path::Path;

use serde_json::Value;

use relay_engine_base::cupo::Tipo;
use relay_engine_base::vida::{estado, vida, Estado, Observado};
use relay_engine_base::vida_lecturas::{procesados, Lecturas};

/// Lane of one launch entry: a review request (`rol = revisor`, or its
/// `REV-` id when the log kept no role) is a reviewer; everything else is a
/// dev.
#[must_use]
pub fn tipo_de(entrada: &Value) -> Tipo {
    if crate::revisores::es_revision(entrada) {
        Tipo::Revisor
    } else {
        Tipo::Dev
    }
}

/// The launch-log entries whose life counts for the quota, plus the claims
/// not logged yet. `corriendo` is the harness answer for one entry
/// (`None` when it cannot observe: fail-closed, it counts). `tipo` keeps one
/// lane (`None` counts every lane): the dev and the review quotas each read
/// only their own.
pub fn vivos_en(
    root: &Path,
    corriendo: &dyn Fn(&Value) -> Option<bool>,
    tipo: Option<Tipo>,
) -> Vec<Value> {
    let log = relay_log::launches_at(root);
    let mut vivos = con_vida(root, &log, corriendo, true, tipo);
    let ids: Vec<&str> = log
        .iter()
        .filter_map(|e| e.get("id").and_then(Value::as_str))
        .collect();
    // Claims not logged yet, served from the table queue: a fileless claim
    // row counts like its file did, in the old walk's name order.
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root));
    for entrada in relay_log::show_queue(base.as_ref(), root) {
        if entrada.suffix != ".json.claim" {
            continue;
        }
        let pid = entrada
            .name
            .strip_suffix(&entrada.suffix)
            .unwrap_or(&entrada.name);
        if !ids.contains(&pid)
            && tipo.is_none_or(|t| tipo_de(&entrada.data) == t)
            && reclamo_vigente(&entrada.data)
        {
            vivos.push(entrada.data);
        }
    }
    vivos
}

/// Whether a claim not logged yet may still become a dev: its launcher is
/// alive, or it never recorded one. A claim whose launcher died is the
/// reconciler's to return, and a `pending` claim is a queue entry the old
/// launcher moved by hand and never started: neither holds a slot, or one
/// stale file blocks every project of the machine.
fn reclamo_vigente(datos: &Value) -> bool {
    if datos.get("status").and_then(Value::as_str) == Some("pending") {
        return false;
    }
    datos
        .get("launcher_pid")
        .and_then(Value::as_u64)
        .is_none_or(relay_engine_base::lanzador::reconciliar::pid_vivo)
}

/// The `log` entries of `tipo` (`None`: every lane) whose life counts
/// (`vivo_para(estado, cupo)`): with `cupo` an unknown life counts too.
pub fn con_vida(
    root: &Path,
    log: &[Value],
    corriendo: &dyn Fn(&Value) -> Option<bool>,
    cupo: bool,
    tipo: Option<Tipo>,
) -> Vec<Value> {
    let hechos = procesados(root);
    let leido = Lecturas::leer(root);
    // One connection for the whole log: opening the base per receipt
    // dominated the motor pass (MOTOR-UNA-CONEXION).
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root));
    log.iter()
        .filter(|e| tipo.is_none_or(|t| tipo_de(e) == t))
        .filter(|e| {
            let campo = |k: &str| e.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
            let (pid, ticket) = (campo("id"), campo("ticket"));
            // FUENTE-UNICA-R4: through the shared reader (never creates the
            // base): no DB file yet answers from the legacy files, a base
            // answers from the table only.
            let recibo = pid.and_then(|p| relay_log::receipt_at_en(base.as_ref(), root, p));
            let o = Observado {
                recibo: recibo.as_ref(),
                en_cola: &|| leido.en_cola(pid, ticket),
                lanzado: &|| true,
                en_gate: &|| leido.en_gate(pid, ticket),
                procesado: &|s| hechos.contains(s),
                firmado: &|pr| leido.firmado(pr),
                corriendo: &|| corriendo(e),
                nacio_muerta: &|| false,
            };
            let (est, visto) = estado(e, &o);
            cuenta(est, visto, cupo, &|| leido.en_gate(pid, ticket))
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

/// The quota answer for one launch entry (`activas`), from the one
/// liveness owner [`crate::reacciones::viveza_de`]
/// (VIVEZA-INACTIVA-NO-ES-MUERTA): a running turn holds its slot, and so
/// does an idle session whose recorded dev process still runs (a background
/// command); dead frees it; `None` when nobody can tell (fail-closed, it
/// counts).
#[must_use]
pub fn corriendo(
    puerto: Option<&dyn crate::lanzador::encolar::Puerto>,
    entry: &Value,
) -> Option<bool> {
    use crate::reacciones::Viveza;
    match crate::reacciones::viveza_de(
        entry,
        puerto,
        relay_core::proceso::viva,
        relay_core::proceso::sigue,
    ) {
        Viveza::Viva => Some(true),
        Viveza::Muerta => Some(false),
        Viveza::NoConsultable(_) => None,
    }
}

/// The launches holding a quota slot whose life nobody could verify, with
/// the reason (ESTADO-POR-HOOKS): `(request id, reason)`. They still count
/// (fail-closed); `relay estado` shows them so the unknown is visible.
#[must_use]
pub fn no_verificables(
    root: &Path,
    puerto: Option<&dyn crate::lanzador::encolar::Puerto>,
) -> Vec<(String, &'static str)> {
    let razon = |e: &Value| match crate::reacciones::viveza_de(
        e,
        puerto,
        relay_core::proceso::viva,
        relay_core::proceso::sigue,
    ) {
        crate::reacciones::Viveza::NoConsultable(r) => Some(r.as_str()),
        _ => None,
    };
    vivos_en(root, &|e| corriendo(puerto, e), None)
        .iter()
        .filter_map(|e| {
            let id = e.get("id").and_then(Value::as_str)?;
            e.get("session")?;
            Some((id.to_string(), razon(e)?))
        })
        .collect()
}

#[cfg(test)]
mod tests_cuenta {
    use super::cuenta;
    use relay_engine_base::vida::Estado;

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
