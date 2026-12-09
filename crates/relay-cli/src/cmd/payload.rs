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
    let mut base = match relay_log::conectar(&relay_log::ruta_db(&raiz)) {
        Ok(base) => base,
        Err(e) => {
            eprintln!("relay request transition: sin base ({e})");
            return 1;
        }
    };
    let sistema = Sistema;
    let instante = sistema.ahora();
    let actor = payload
        .get("actor")
        .and_then(Value::as_str)
        .unwrap_or("relay-cli");
    let siguiente: i64 = base
        .query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM eventos", [], |fila| {
            fila.get(0)
        })
        .unwrap_or(1);
    let origen = format!(
        "{}#{}",
        payload
            .get("origen")
            .and_then(Value::as_str)
            .unwrap_or("puente-py"),
        siguiente
    );
    match relay_log::proyectar_recibo(
        &mut base,
        &raiz,
        &id,
        &datos,
        instante.as_str(),
        actor,
        &origen,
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
