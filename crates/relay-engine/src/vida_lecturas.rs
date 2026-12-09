//! The sources [`crate::vida`] decides over, read from an inbox
//! (RUST-91A-LANZADOR L2c): ports `store._en_cola`, `_en_gate`, `_firmado`
//! and `launch_queue.devs_procesados`. The receipt comes from `relay-log`.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

use crate::lanzador::tick::qdir;
use crate::vida::Estado;

/// Queue suffixes in the Python order (`store._SUFIJOS_COLA`).
const SUFIJOS_COLA: [&str; 4] = [".json", ".json.claim", ".json.blocked", ".json.discarded"];

/// The queue suffix state of `pid` (or of `ticket` without an id).
#[must_use]
pub fn en_cola(root: &Path, pid: Option<&str>, ticket: Option<&str>) -> Option<Estado> {
    let mut nombres: Vec<String> = std::fs::read_dir(qdir(root))
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    nombres.sort();
    for sufijo in SUFIJOS_COLA {
        let estado = match sufijo {
            ".json.discarded" => Estado::Descartado,
            ".json.blocked" => Estado::Bloqueado,
            _ => Estado::Encolado,
        };
        for nombre in nombres.iter().filter(|n| n.ends_with(sufijo)) {
            let Some(datos) = std::fs::read_to_string(qdir(root).join(nombre))
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .filter(Value::is_object)
            else {
                continue;
            };
            let base = nombre.split(".json").next().unwrap_or("");
            let campo = |k: &str| datos.get(k).and_then(Value::as_str);
            let es = match pid {
                Some(p) => campo("id") == Some(p) || base == p,
                None => ticket.is_some() && campo("ticket") == ticket,
            };
            if es {
                return Some(estado);
            }
        }
    }
    None
}

/// A live `entrega` of `pid` (or `ticket`) waits in the gate queue of `gestion`.
#[must_use]
pub fn en_gate(gestion: &Path, pid: Option<&str>, ticket: Option<&str>) -> bool {
    if pid.is_none() && ticket.is_none() {
        return false;
    }
    let Ok(filas) = relay_gate::cola_io::leer(gestion) else {
        return false;
    };
    filas.iter().any(|f| {
        let pedido = f.resto.get("request_id").and_then(Value::as_str);
        f.tipo == "entrega"
            && relay_gate::cola::VIVOS.contains(&f.estado.as_str())
            && match pid {
                Some(p) => pedido == Some(p),
                None => f.ticket.as_deref() == ticket,
            }
    })
}

/// Sessions the reap already processed (`.lanzar/.aviso-dev`).
#[must_use]
pub fn procesados(root: &Path) -> BTreeSet<String> {
    std::fs::read_to_string(qdir(root).join(".aviso-dev"))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// The PR carries the role signature in `gestion/.sesiones/aprobaciones.jsonl`.
#[must_use]
pub fn firmado(gestion: &Path, pr: &Value) -> bool {
    let Ok(texto) = std::fs::read_to_string(gestion.join(".sesiones/aprobaciones.jsonl")) else {
        return false;
    };
    texto
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .any(|f| {
            f.get("pr") == Some(pr)
                && matches!(f.get("por").and_then(Value::as_str), Some("po" | "tecnica"))
        })
}

/// Bridge `vida.estado` (owner 2026-12-08, c2): the state of one request
/// read from the inbox. Only the harness stays with the caller: when the
/// decision reaches it the answer is `{"estado":"lanzado","harness":true}`
/// and the caller asks its port (`activas`, `nacio_muerta`).
///
/// # Errors
/// Without `root` or `entry`.
pub fn atender_estado(payload: &Value) -> Result<Value, String> {
    let root = payload
        .get("root")
        .and_then(Value::as_str)
        .ok_or("vida.estado: payload needs root")?;
    let entry = payload
        .get("entry")
        .filter(|e| e.is_object())
        .ok_or("vida.estado: payload needs entry")?;
    let root = Path::new(root);
    let gestion = root.parent().unwrap_or(root).to_path_buf();
    let campo = |k: &str| {
        entry
            .get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let (pid, ticket) = (campo("id"), campo("ticket"));
    // The caller may hand the receipt it already read (legacy ids, ticket-only).
    let dado = payload
        .get("recibo")
        .map(|r| Some(r.clone()).filter(Value::is_object));
    let recibo = dado.unwrap_or_else(|| {
        pid.and_then(|p| {
            let id = relay_core::ids::PedidoId::nuevo(p).ok()?;
            let base = relay_log::conectar(&relay_log::ruta_db(root)).ok()?;
            relay_log::mostrar_recibo(&base, root, &id).ok().flatten()
        })
    });
    let pedidos = payload.get("pedidos").and_then(Value::as_array);
    let gate_vivo = || match pedidos {
        Some(filas) => filas.iter().any(|f| {
            let s = |k: &str| f.get(k).and_then(Value::as_str);
            s("tipo") == Some("entrega")
                && s("estado").is_some_and(|e| relay_gate::cola::VIVOS.contains(&e))
                && match pid {
                    Some(p) => s("request_id") == Some(p),
                    None => ticket.is_some() && s("ticket") == ticket,
                }
        }),
        None => en_gate(&gestion, pid, ticket),
    };
    let lanzado = || {
        super::lanzador::cuota::registros(root)
            .iter()
            .any(|e| e.get("id").and_then(Value::as_str) == pid)
    };
    let preguntado = std::cell::Cell::new(false);
    let hechos = procesados(root);
    let o = crate::vida::Observado {
        recibo: recibo.as_ref(),
        en_cola: &|| en_cola(root, pid, ticket),
        lanzado: &lanzado,
        en_gate: &gate_vivo,
        procesado: &|s| hechos.contains(s),
        firmado: &|pr| firmado(&gestion, pr),
        corriendo: &|| {
            preguntado.set(true);
            None
        },
        nacio_muerta: &|| false,
    };
    let (estado, visto) = crate::vida::estado(entry, &o);
    Ok(serde_json::json!({
        "estado": estado.nombre(),
        "harness": preguntado.get(),
        "desconocido": !visto && !preguntado.get(),
    }))
}
