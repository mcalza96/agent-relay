//! Queue writes of the launcher (RUST-91A-LANZADOR): the claim of a request
//! and its refusal, from `launch.try_launch_one`. Every write of
//! `.lanzar/<id>.json*` goes through `relay-log`, the single writer, with
//! the payload `messaging.store._cuerpo_recibo` built.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::lanzador::elegir::Candidato;
use relay_engine_base::ops::titulo;

const SUFIJOS: [&str; 5] = [
    ".json.claim",
    ".json.blocked",
    ".json.discarded",
    ".json",
    ".delivery",
];

/// Writes `datos` as the queue file `ruta` of `inbox` through `relay-log`:
/// the single queue writer. Every caller hands the complete queue document,
/// so the stored keys it does not name (except `_`-prefixed ones) leave as
/// an explicit removal list — the wholesale drop the pre-merge `_ruta`
/// replacement made, now computed once here instead of per caller.
pub fn escribir(inbox: &Path, ruta: &Path, datos: &Value, cuando: &str) -> Result<Value, String> {
    let texto = ruta.display().to_string();
    let nombre = ruta
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let id = nombre
        .split(".json")
        .next()
        .unwrap_or("")
        .split(".delivery")
        .next()
        .unwrap_or("");
    let pid = relay_core::ids::PedidoId::nuevo(id).map_err(|e| e.to_string())?;
    let mut carga: Map<String, Value> = datos
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| !k.starts_with('_'))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    carga.insert("id".into(), json!(id));
    let sufijo = SUFIJOS
        .iter()
        .find(|s| texto.ends_with(*s))
        .copied()
        .unwrap_or("");
    carga.insert("_sufijo".into(), json!(sufijo));
    carga.insert("_ruta".into(), json!(texto));
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).map_err(|e| e.to_string())?;
    // The stored keys this document does not name leave explicitly: the
    // merge in `registrar_recibo_con_quitar` would otherwise resurrect
    // every key the caller removed from its copy (claim keys of a returned
    // request, the dead attempt's session of a requeued review, …).
    let quitar: Vec<String> = relay_log::receipt_at_en(Some(&base), inbox, id)
        .and_then(|d| d.as_object().cloned())
        .map(|guardado| {
            guardado
                .keys()
                .filter(|c| !c.starts_with('_') && !carga.contains_key(*c))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    // `origen` is UNIQUE in `eventos`: el escritor lo numera dentro de
    // su transacción; aquí solo va el prefijo.
    relay_log::registrar_recibo_con_quitar(
        &mut base,
        inbox,
        &pid,
        &Value::Object(carga),
        &quitar.iter().map(String::as_str).collect::<Vec<&str>>(),
        cuando,
        "lanzador",
        relay_log::Origen::numerado(format!("lanzador/{id}")),
    )
    .map_err(|e| e.to_string())
}

/// Blocks `c` with `error`; `false` when it was already blocked with it (no write, no notice).
pub fn bloquear(
    inbox: &Path,
    c: &mut Candidato,
    error: &str,
    cuando: &str,
) -> Result<bool, String> {
    if c.campo("status") == Some("blocked") && c.campo("error") == Some(error) {
        return Ok(false);
    }
    if let Some(m) = c.datos.as_object_mut() {
        m.insert("status".into(), json!("blocked"));
        m.insert("error".into(), json!(error));
        // A refused request is no reservation: a leftover `fase` kept it
        // looking claimed and `abierto_sin` refused its relaunch (84 zombies).
        m.remove("fase");
    }
    escribir(inbox, &c.ruta, &c.datos, cuando)?;
    Ok(true)
}

/// Claims `c` for the launcher `pid`: `launching`, one title per attempt,
/// phase `reservado`. The claim is one transition through the single
/// writer: the row suffix and the file land on `.json.claim` together and
/// the pending file is retired.
pub fn reclamar(
    inbox: &Path,
    c: &mut Candidato,
    pid: u32,
    cuando: &str,
) -> Result<PathBuf, String> {
    let titulo = titulo(
        c.campo("ticket").unwrap_or(""),
        c.campo("id").unwrap_or(""),
        c.datos.get("intentos").and_then(Value::as_i64).unwrap_or(0),
    );
    if let Some(m) = c.datos.as_object_mut() {
        m.insert("status".into(), json!("launching"));
        m.insert("launcher_pid".into(), json!(pid));
        m.insert("title".into(), json!(titulo));
        m.insert("fase".into(), json!("reservado"));
    }
    let reclamado = PathBuf::from(format!("{}.claim", c.ruta.display()));
    escribir(inbox, &reclamado, &c.datos, cuando)?;
    if reclamado != c.ruta {
        // Retire the pending compat file after the transition landed; a
        // table-served candidate may have no file at all.
        let _ = std::fs::remove_file(&c.ruta);
    }
    c.ruta.clone_from(&reclamado);
    Ok(reclamado)
}
