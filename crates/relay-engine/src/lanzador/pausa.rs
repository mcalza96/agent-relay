//! Pausing a harness whose quota ran out (RUST-91A-LANZADOR L3): ports
//! `wake_loop.atender_cuota` over [`relay_engine_base::despertar_cuota::cuota_atender`].
//! The mark keeps the live sessions of that harness (they come back on
//! resume); the notice goes once, to the owner's assistant and the PO.

use crate::lanzador::vivos::con_vida;
use relay_engine_base::despertar_cuota::{cuota_atender, ruta_cuota};
use serde_json::Value;
use std::path::Path;

/// Writes the mark and warns once; `true` when it created the mark.
pub fn atender(
    root: &Path,
    relay: Option<&Path>,
    harness: &str,
    reanudar: &str,
    corriendo: &dyn Fn(&Value) -> Option<bool>,
) -> Result<bool, String> {
    let ruta = ruta_cuota(root, harness).ok_or_else(|| format!("harness invalido {harness:?}"))?;
    let previa: Option<Value> = std::fs::read_to_string(&ruta)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    let del_harness: Vec<Value> = relay_log::launches_at(root)
        .into_iter()
        .filter(|e| e.get("harness").and_then(Value::as_str) == Some(harness))
        .filter(|e| {
            e.get("session")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
        })
        .collect();
    let sesiones: Vec<String> = con_vida(root, &del_harness, corriendo, false, None)
        .iter()
        .filter_map(|e| e.get("session").and_then(Value::as_str).map(str::to_string))
        .collect();
    let r = cuota_atender(previa.as_ref(), harness, reanudar, &sesiones);
    if r.get("creada").and_then(Value::as_bool) != Some(true) {
        return Ok(false);
    }
    std::fs::write(&ruta, r["marca"].to_string()).map_err(|e| e.to_string())?;
    let texto = r["texto"].as_str().unwrap_or("");
    let entorno = crate::avisos_real::EntornoReal {
        root: root.to_path_buf(),
        relay: relay.map(Path::to_path_buf),
    };
    for clase in ["al-dueno", "decision"] {
        let envio = relay_avisos::envio::Envio {
            clase,
            remitente: "cuota",
            texto,
            ..relay_avisos::envio::Envio::default()
        };
        let _ = relay_avisos::envio::enviar(root, &envio, &entorno);
    }
    Ok(true)
}
