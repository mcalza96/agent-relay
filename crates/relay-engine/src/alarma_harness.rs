//! REGISTRO-TRAS-MERGE E: sin servicio del harness, alarma al PO.
//!
//! El motor que no encuentra el servicio del harness de un PM vivo alarma
//! al PO (estado + push), una vez por caída: la decisión ([`decidir`], op
//! `harness.alarma`) es pura sobre el índice de hechos; quien llama lee el
//! índice, escribe el hecho y envía el estado + push.

#![forbid(unsafe_code)]

use serde_json::{json, Value};

/// Clase del hecho que marca la caída avisada.
pub const CLASE: &str = "harness-caido";

/// Puro: ¿se alarma por este harness?
///
/// `registrado` dice si el PM está vivo (sesión en el registro);
/// `servicio` es `"caido"` cuando el puerto no lo encuentra; `avisados`
/// trae los heads ya avisados para este harness (una vez por caída: con el
/// servicio arriba no se llama, y al recuperarse quien llama limpia el
/// hecho para que la próxima caída vuelva a avisar).
pub fn decidir(
    harness: &str,
    registrado: bool,
    servicio: &str,
    head: &str,
    avisados: &[String],
) -> Option<String> {
    if harness.is_empty() || head.is_empty() {
        return None;
    }
    if !registrado {
        return None;
    }
    if servicio != "caido" {
        return None;
    }
    if avisados.iter().any(|h| h == head) {
        return None;
    }
    Some(format!(
        "sin servicio {harness}: el PM cae a hook+check; revisa el servicio"
    ))
}

/// `harness.alarma`: la decisión como op del puente.
pub fn op_harness_alarma(payload: &Value) -> Result<Value, String> {
    let harness = payload
        .get("harness")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let registrado = payload
        .get("registrado")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let servicio = payload
        .get("servicio")
        .and_then(Value::as_str)
        .unwrap_or("");
    let head = payload
        .get("head")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let avisados: Vec<String> = payload
        .get("avisados")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    match decidir(&harness, registrado, servicio, &head, &avisados) {
        Some(motivo) => Ok(json!({"alarmar": true, "head": head, "motivo": motivo})),
        None => Ok(json!({"alarmar": false, "head": head})),
    }
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn caido_y_no_avisado_alarma() {
        let m = decidir("opencode", true, "caido", "M-1", &[]).expect("alarma");
        assert!(m.contains("opencode"), "{m}");
    }

    #[test]
    fn ya_avisado_no_repite() {
        assert!(decidir("opencode", true, "caido", "M-1", &["M-1".to_string()]).is_none());
    }

    #[test]
    fn sin_registro_o_servicio_activo_no_alarma() {
        assert!(decidir("opencode", false, "caido", "M-1", &[]).is_none());
        assert!(decidir("opencode", true, "activo", "M-1", &[]).is_none());
        assert!(decidir("", true, "caido", "M-1", &[]).is_none());
    }
}
