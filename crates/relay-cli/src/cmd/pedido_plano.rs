//! `relay pedido transicionar --payload-json` (RUST-22): modo puente.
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
        "uso: relay pedido transicionar --payload-json \
         {{\"id\":ID,\"datos\":{{...}},\"inbox\":DIR,\"origen\":CLAVE}}"
    );
    2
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
            eprintln!("relay pedido transicionar: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    let Some(id_texto) = payload.get("id").and_then(Value::as_str) else {
        return uso();
    };
    let id = match PedidoId::nuevo(id_texto) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("relay pedido transicionar: id invalido ({e})");
            return 1;
        }
    };
    let datos = payload.get("datos").cloned().unwrap_or_default();
    let raiz = PathBuf::from(payload.get("inbox").and_then(Value::as_str).unwrap_or("."));
    let mut base = match relay_log::conectar(&relay_log::ruta_db(&raiz)) {
        Ok(base) => base,
        Err(e) => {
            eprintln!("relay pedido transicionar: sin base ({e})");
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
                eprintln!("relay pedido transicionar: no serializa ({e})");
                1
            }
        },
        Err(e) => {
            eprintln!("relay pedido transicionar: {e}");
            1
        }
    }
}
