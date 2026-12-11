//! `relay store --payload-json` (RUST-91B): the opencode store reads, natively.
//!
//! Serves the last Python readers of the deleted `adapters/opencode/wake.py`
//! (`_store_sesion_estado`, `_store_sesion_muerta`, `_store_sesiones`): the
//! remaining Python call sites (`sesiones_puerto` in
//! `scripts/wakeup/sessions.py`, `_muerta` in `scripts/cli/relay.py`) ask
//! the binary instead of importing the adapter. Same decisions, no logic
//! left in Python. Errors answer `{"error": msg}` with code 0 (like
//! `relay sesiones --payload-json`): the caller stays fail-closed.
//!
//! Ops (payload `{"op": OP, "sid": SID?, "db": PATH?, "harness": H?}`):
//!
//! - `estado`: `{"estado": "ocupada"|"inactiva"|"muerta"|null}` (`None`
//!   when the store cannot answer).
//! - `sesiones`: `{"sesiones": [{id, directorio, titulo}]}` (live only,
//!   empty when unreadable).
//! - `muerta`: `{"muerta": bool}` (alive or unreadable is not dead).
//!
//! An explicit `harness` scopes the read to its store: any harness but the
//! owned one answers fail-closed at once (the deleted Python raised
//! `LookupError` for it). Without `harness` the caller already scoped.
//!
//! Without `db` the store resolves like the deleted module default
//! (`$OPENCODE_DB`, else `~/.local/share/opencode/opencode.db`); without a
//! home either, the store reads as unreadable. An explicit `db` points at a
//! fixture (tests) and reads the stored marks as-is, exactly like the
//! Python `_db(db_path)` it replaces.
#![forbid(unsafe_code)]

use relay_core::entorno::Sistema;
use relay_harness::sesion::Opencode;
use relay_harness::tienda;
use serde_json::{json, Value};
use std::path::PathBuf;

fn uso() -> i32 {
    eprintln!("uso: relay store --payload-json '{{\"op\":OP, ...}}'");
    2
}

fn error(mensaje: String) -> i32 {
    println!("{}", json!({"error": mensaje}));
    0
}

fn texto(payload: &Value, clave: &str) -> String {
    payload
        .get(clave)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// Store under test (`db`) or the running one (`$OPENCODE_DB`/home).
/// `None` reads as unreadable, like a missing base in Python.
fn abrir(payload: &Value) -> Option<Opencode> {
    let db = texto(payload, "db");
    if !db.is_empty() {
        return Some(Opencode::en(PathBuf::from(db)));
    }
    Opencode::del_entorno(&Sistema)
}

fn con_tienda(payload: &Value, f: impl FnOnce(&Opencode) -> Value) -> i32 {
    let Some(tienda) = abrir(payload) else {
        return con_nada(payload);
    };
    println!("{}", f(&tienda));
    0
}

/// Fail-closed answers without a store: `null`, `false`, empty.
fn con_nada(payload: &Value) -> i32 {
    match payload.get("op").and_then(Value::as_str).unwrap_or("") {
        "estado" => println!("{}", json!({"estado": null})),
        "sesiones" => println!("{}", json!({"sesiones": []})),
        "muerta" => println!("{}", json!({"muerta": false})),
        op => return error(format!("op desconocida {op:?}")),
    }
    0
}

pub fn run(args: &[String]) -> i32 {
    let Some(indice) = args.iter().position(|a| a == "--payload-json") else {
        return uso();
    };
    let Some(crudo) = args.get(indice + 1) else {
        return uso();
    };
    let payload: Value = match serde_json::from_str(crudo) {
        Ok(valor) => valor,
        Err(e) => {
            eprintln!("relay store: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    match payload.get("op").and_then(Value::as_str).unwrap_or("") {
        "estado" => {
            let sid = texto(&payload, "sid");
            if !tienda::propia(&texto(&payload, "harness")) {
                return con_nada(&payload);
            }
            con_tienda(
                &payload,
                |t| json!({"estado": tienda::estado_texto(t, &sid)}),
            )
        }
        "sesiones" => {
            if !tienda::propia(&texto(&payload, "harness")) {
                return con_nada(&payload);
            }
            con_tienda(&payload, |t| {
                json!({"sesiones": tienda::vivas(t).iter().map(|s| json!({
                "id": s.id,
                "directorio": s.directorio,
                "titulo": s.titulo,
            })).collect::<Vec<_>>()})
            })
        }
        "muerta" => {
            let sid = texto(&payload, "sid");
            if !tienda::propia(&texto(&payload, "harness")) {
                return con_nada(&payload);
            }
            con_tienda(&payload, |t| json!({"muerta": tienda::muerta(t, &sid)}))
        }
        op => error(format!("op desconocida {op:?}")),
    }
}
