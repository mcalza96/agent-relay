//! `relay request preview --payload-json {"op": ...}` (RUST-66).
//!
//! Bridge for `worktree/preview.py` and `worktree/close.py`: observe a local
//! preview (identity, listeners, loopback) and stop it by identity. A refusal
//! comes back as `{"error": <recipe>}` with exit 0; exit 1 only for a
//! malformed payload.

use relay_request::preview::{self, ErrorPreview};
use relay_request::preview_sistema::Lsof;
use serde_json::{json, Value};

fn responder(valor: Value) -> i32 {
    println!("{valor}");
    0
}

fn o_error(r: Result<Value, ErrorPreview>) -> i32 {
    responder(r.unwrap_or_else(|e| json!({"error": e.to_string()})))
}

/// Entry point: `args` are what follows `request preview`.
pub fn run(args: &[String]) -> i32 {
    let crudo = args
        .iter()
        .position(|a| a == "--payload-json")
        .and_then(|i| args.get(i + 1));
    let Some(crudo) = crudo else {
        eprintln!("uso: relay request preview --payload-json {{\"op\":OP, ...}}");
        return 2;
    };
    let payload: Value = match serde_json::from_str(crudo) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("relay request preview: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    let campo = |k: &str| payload.get(k).cloned().unwrap_or(Value::Null);
    let mut p = Lsof;
    match payload.get("op").and_then(Value::as_str).unwrap_or("") {
        "preview.identidad" => {
            o_error(preview::identidad(&p, &campo("pid")).map(|i| json!({"identidad": i})))
        }
        "preview.escuchas" => {
            o_error(preview::escuchas(&p, &campo("puerto")).map(|s| json!({"pids": s})))
        }
        "preview.loopback" => o_error(
            preview::solo_loopback(&p, &campo("pid"), &campo("puerto"))
                .map(|b| json!({"loopback": b})),
        ),
        "preview.misma" => {
            let observado = serde_json::from_value(campo("observado")).ok();
            responder(json!({"misma": preview::misma(observado.as_ref(), &campo("esperado"))}))
        }
        "preview.viva" => o_error(preview::viva(&p, &campo("preview")).map(|b| json!({"viva": b}))),
        "preview.detener" => {
            o_error(preview::detener(&mut p, &campo("preview")).map(|()| json!({"ok": true})))
        }
        otra => {
            eprintln!("relay request preview: op desconocida {otra:?}");
            1
        }
    }
}
