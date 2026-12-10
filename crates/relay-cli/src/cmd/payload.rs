//! `relay request transition --payload-json` (RUST-22): modo puente.
//!
//! Recibe el recibo legado completo que arma `worktree/transition.py` y lo
//! proyecta con `relay-log`. La firma del subcomando no cambia: el modo plano
//! solo añade una entrada JSON para los puentes, sin lógica en Python.

use relay_core::entorno::{Reloj, Sistema};
use relay_core::ids::PedidoId;
use serde_json::Value;
use std::path::PathBuf;

fn uso() -> i32 {
    eprintln!(
        "uso: relay request transition --payload-json \
         {{\"id\":ID,\"datos\":{{...}},\"inbox\":DIR,\"origen\":CLAVE}}"
    );
    2
}

/// `relay request show --payload-json {"id":ID,"inbox":DIR}`: un recibo por el puente.
///
/// Misma superficie que `request transition`: el llamador pide y el puente
/// lee por el camino real (`relay-log`), sin lógica. Sin fila ni archivo,
/// `null` con salida 0; sin base, error.
/// `{"ids":[...],"inbox":DIR}`: every receipt in one call (PANEL-RECIBOS-LOTE).
/// Prints `{"recibos":{id: recibo|null}}`; an id that is not a valid
/// `PedidoId` is left out, so the caller reads its file as it did alone.
fn mostrar_lote(payload: &Value, ids: &[Value]) -> i32 {
    let validos: Vec<PedidoId> = ids
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|s| PedidoId::nuevo(s).ok())
        .collect();
    let raw = PathBuf::from(payload.get("inbox").and_then(Value::as_str).unwrap_or("."));
    let raiz = relay_core::inbox::resolve_inbox(&raw);
    // PANEL-SIN-CREAR-BASE: a read never creates the event DB (the panel
    // must leave the management dir byte for byte as it found it).
    let ruta = relay_log::ruta_db(&raiz);
    let resultado = if ruta.exists() {
        relay_log::conectar(&ruta)
            .and_then(|base| relay_log::mostrar_recibos(Some(&base), &raiz, &validos))
    } else {
        relay_log::mostrar_recibos(None, &raiz, &validos)
    };
    match resultado {
        Ok(recibos) => {
            println!("{}", serde_json::json!({ "recibos": recibos }));
            0
        }
        Err(e) => {
            eprintln!("relay request show: sin base ({e})");
            1
        }
    }
}

pub fn mostrar(args: &[String]) -> i32 {
    let Some(indice) = args.iter().position(|a| a == "--payload-json") else {
        eprintln!("uso: relay request show --payload-json {{\"id\":ID,\"inbox\":DIR}}");
        return 2;
    };
    let Some(crudo) = args.get(indice + 1) else {
        eprintln!("uso: relay request show --payload-json {{\"id\":ID,\"inbox\":DIR}}");
        return 2;
    };
    let payload: Value = match serde_json::from_str(crudo) {
        Ok(valor) => valor,
        Err(e) => {
            eprintln!("relay request show: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    if let Some(ids) = payload.get("ids").and_then(Value::as_array) {
        return mostrar_lote(&payload, ids);
    }
    let Some(id_texto) = payload.get("id").and_then(Value::as_str) else {
        eprintln!("uso: relay request show --payload-json {{\"id\":ID,\"inbox\":DIR}}");
        return 2;
    };
    let id = match PedidoId::nuevo(id_texto) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("relay request show: id invalido ({e})");
            return 1;
        }
    };
    let raiz = relay_core::inbox::resolve_inbox(&PathBuf::from(
        payload.get("inbox").and_then(Value::as_str).unwrap_or("."),
    ));
    let base = match relay_log::conectar(&relay_log::ruta_db(&raiz)) {
        Ok(base) => base,
        Err(e) => {
            eprintln!("relay request show: sin base ({e})");
            return 1;
        }
    };
    match relay_log::mostrar_recibo(&base, &raiz, &id) {
        Ok(recibo) => match serde_json::to_string(&recibo) {
            Ok(texto) => {
                println!("{texto}");
                0
            }
            Err(e) => {
                eprintln!("relay request show: no serializa ({e})");
                1
            }
        },
        Err(e) => {
            eprintln!("relay request show: {e}");
            1
        }
    }
}

/// Proyecta el recibo del puente y devuelve el dict vigente por stdout.
///
/// Two shapes (RUST-93B2-HUBS-OPS B2), one guard:
///
/// - Typed change: top-level `a`/`quitar`/`esperado`/`commit` carry the
///   change (`recibo_escritor::Cambio`) and `datos` its partial fields; the
///   merge, the compare-and-swap photo, the worktree proof and the launch
///   lock live in `recibo_escritor::actualizar`. Production callers
///   (`gate/queue`, `gate/queue_exec`, `worktree/delivery`) send this shape
///   instead of importing `messaging.store`.
/// - Legacy merged receipt: `datos` is the whole receipt (queue stages and
///   direct file updates). It is validated with the same rule
///   (`recibo_escritor::rechazar`) before projecting: a terminal receipt
///   never reopens, `delivered` never regresses, and a foreign id creates
///   no ghost claim.
///
/// Both shapes refuse what the old Python writer refused, natively.
pub fn transicionar(args: &[String]) -> i32 {
    let Some(indice) = args.iter().position(|a| a == "--payload-json") else {
        return uso();
    };
    let Some(crudo) = args.get(indice + 1) else {
        return uso();
    };
    let payload: Value = match serde_json::from_str(crudo) {
        Ok(valor) => valor,
        Err(e) => {
            eprintln!("relay request transition: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    let Some(id_texto) = payload.get("id").and_then(Value::as_str) else {
        return uso();
    };
    let id = match PedidoId::nuevo(id_texto) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("relay request transition: id invalido ({e})");
            return 1;
        }
    };
    let datos = payload.get("datos").cloned().unwrap_or_default();
    let raw = PathBuf::from(payload.get("inbox").and_then(Value::as_str).unwrap_or("."));
    let raiz = relay_core::inbox::resolve_inbox(&raw);
    let sistema = Sistema;
    let instante = sistema.ahora();
    let actor = payload
        .get("actor")
        .and_then(Value::as_str)
        .unwrap_or("relay-cli");
    if es_cambio(&payload) {
        return transicionar_cambio(&payload, &raiz, &id, &datos, actor, &instante);
    }
    legacy(&payload, &raiz, &id, &datos, actor, &instante)
}

/// A typed change carries the transition apart from the merged receipt.
fn es_cambio(payload: &Value) -> bool {
    payload.get("a").is_some()
        || payload.get("quitar").is_some()
        || payload.get("esperado").is_some()
        || payload.get("commit").is_some()
}

/// Typed change through the single writer (`recibo_escritor::actualizar`):
/// lock, re-read, CAS photo, commit proof and the B2 guards, then project.
fn transicionar_cambio(
    payload: &Value,
    raiz: &std::path::Path,
    id: &PedidoId,
    datos: &Value,
    actor: &str,
    _instante: &relay_core::evento::Instante,
) -> i32 {
    let mut campos = match datos.as_object() {
        Some(mapa) => mapa.clone(),
        None => {
            eprintln!("relay request transition: --payload-json datos must be a JSON object");
            return 1;
        }
    };
    // A stale `_ruta`/`_sufijo` never leaks into the receipt fields.
    campos.remove("_ruta");
    campos.remove("_sufijo");
    let quitar: Vec<String> = payload
        .get("quitar")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let cambio = relay_request::recibo_escritor::Cambio {
        a: payload.get("a").and_then(Value::as_str).map(str::to_string),
        datos: campos,
        quitar,
        esperado: payload.get("esperado").filter(|v| !v.is_null()).cloned(),
        commit: payload
            .get("commit")
            .and_then(Value::as_str)
            .map(str::to_string),
        ruta: payload
            .get("ruta")
            .and_then(Value::as_str)
            .map(std::path::PathBuf::from),
        mensaje_cambio: payload
            .get("mensaje_cambio")
            .and_then(Value::as_str)
            .map(str::to_string),
    };
    if cambio.a.is_none() && cambio.datos.is_empty() && cambio.quitar.is_empty() {
        eprintln!("relay request transition: empty change writes nothing");
        return 1;
    }
    match relay_request::recibo_escritor::actualizar(raiz, id.as_str(), &cambio, actor) {
        Ok(recibo) => match serde_json::to_string(&recibo) {
            Ok(texto) => {
                println!("{texto}");
                0
            }
            Err(e) => {
                eprintln!("relay request transition: no serializa ({e})");
                1
            }
        },
        Err(e) => {
            eprintln!("relay request transition: {e}");
            1
        }
    }
}

/// The live receipt of a legacy merged payload: the resolved stage file
/// first (queue stages project their own path), then the single reader.
fn vigente_legacy(raiz: &std::path::Path, id: &PedidoId, datos: &Value) -> Value {
    if let Some(ruta) = datos.get("_ruta").and_then(Value::as_str) {
        if let Some(valor) = std::fs::read_to_string(ruta)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .filter(Value::is_object)
        {
            return valor;
        }
    }
    relay_request::recibo_escritor::leer_recibo(raiz, id.as_str()).unwrap_or(Value::Null)
}

/// Legacy merged receipt, validated with the one B2 rule before projecting.
fn legacy(
    payload: &Value,
    raiz: &std::path::Path,
    id: &PedidoId,
    datos: &Value,
    actor: &str,
    instante: &relay_core::evento::Instante,
) -> i32 {
    let vigente = vigente_legacy(raiz, id, datos);
    let origen = vigente.get("status").and_then(Value::as_str);
    let destino = datos.get("status").and_then(Value::as_str);
    if let Some(motivo) = relay_request::recibo_escritor::rechazar(origen, destino) {
        eprintln!("relay request transition: {motivo}");
        return 1;
    }
    if destino == Some("closed") && !vigente.get("verified").is_some_and(valor_verificado) {
        let sin_merge = datos.get("sin_merge") == Some(&serde_json::Value::Bool(true));
        if !sin_merge {
            eprintln!(
                "relay request transition: pasar a closed sin retiro verificado no está permitido"
            );
            return 1;
        }
    }
    let mut base = match relay_log::conectar(&relay_log::ruta_db(raiz)) {
        Ok(base) => base,
        Err(e) => {
            eprintln!("relay request transition: sin base ({e})");
            return 1;
        }
    };
    let siguiente: i64 = base
        .query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM eventos", [], |fila| {
            fila.get(0)
        })
        .unwrap_or(1);
    let origen_evento = format!(
        "{}#{}",
        payload
            .get("origen")
            .and_then(Value::as_str)
            .unwrap_or("puente-py"),
        siguiente
    );
    match relay_log::proyectar_recibo(
        &mut base,
        raiz,
        id,
        datos,
        instante.as_str(),
        actor,
        &origen_evento,
    ) {
        Ok(recibo) => match serde_json::to_string(&recibo) {
            Ok(texto) => {
                println!("{texto}");
                0
            }
            Err(e) => {
                eprintln!("relay request transition: no serializa ({e})");
                1
            }
        },
        Err(e) => {
            eprintln!("relay request transition: {e}");
            1
        }
    }
}

/// Python truthiness of the integrated SHA: `true` or a non-empty string.
fn valor_verificado(valor: &Value) -> bool {
    match valor {
        Value::Bool(b) => *b,
        Value::String(t) => !t.is_empty(),
        _ => false,
    }
}
