//! `relay signatures <op> --payload-json` (RUST-84B): friction detectors.
//!
//! Native port of `scripts/core/signatures.py`. The Python module stays as
//! the bridge (`core/rust_puente.py::llamar`) while `session_archive` and
//! `observe` still import it; every op takes the drained inputs and returns
//! the signatures, so the command never reads the clock, the environment or
//! the filesystem.
//!
//! `relay signatures <repetition|tool_error|turn_error|compaction|
//! guard_block|guard_unparsed|guard_first_seen> --payload-json '{...}'`
//! prints one JSON object (`{"firmas": [...]}` or `{"n": N}`), so the
//! bridge never parses rendered text.
//!
//! Ops mirror the Python detectors 1:1 over batch payloads (one bridge
//! crossing per detector call):
//! `repetition` (`{"eventos": [...], "umbral": N}`),
//! `tool_error`/`turn_error`/`compaction` (`{"eventos"|"errores": ...}`),
//! `guard_block`/`guard_unparsed`/`guard_first_seen`
//! (`{"bloqueos": "log..."|[...], "sid": "..."|null}`).
#![forbid(unsafe_code)]

use relay_observe::firmas::{
    bloqueo_guard, bloqueo_no_parsean, bloqueo_primera_vez, compactacion, error_herramienta,
    error_turno, repeticion, Firma,
};
use serde_json::{Map, Value};

fn uso() -> i32 {
    eprintln!(
        "uso: relay signatures <repetition|tool_error|turn_error|compaction|\
         guard_block|guard_unparsed|guard_first_seen> --payload-json '{{...}}'"
    );
    2
}

pub(crate) fn tomar(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn eventos(payload: &Value) -> Vec<Value> {
    payload
        .get("eventos")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn bloqueos(payload: &Value) -> Value {
    payload.get("bloqueos").cloned().unwrap_or(Value::Null)
}

fn sid(payload: &Value) -> Option<String> {
    payload
        .get("sid")
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn firmas_json(firmas: Vec<Firma>) -> Value {
    Value::Array(firmas.into_iter().map(|f| f.json()).collect())
}

fn objeto(clave: &str, valor: Value) -> Value {
    let mut o = Map::new();
    o.insert(clave.to_string(), valor);
    Value::Object(o)
}

/// Runs one op over the payload; the JSON value goes to stdout.
pub fn ejecutar_op(sub: &str, payload: &Value) -> Result<Value, String> {
    match sub {
        "repetition" => {
            let umbral = payload.get("umbral").and_then(Value::as_u64).unwrap_or(3) as usize;
            Ok(objeto(
                "firmas",
                firmas_json(repeticion(&eventos(payload), umbral)),
            ))
        }
        "tool_error" => Ok(objeto(
            "firmas",
            firmas_json(error_herramienta(&eventos(payload))),
        )),
        "turn_error" => {
            let errores = payload
                .get("errores")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            Ok(objeto("firmas", firmas_json(error_turno(&errores))))
        }
        "compaction" => {
            let entrada = payload.get("eventos").cloned().unwrap_or(Value::Null);
            Ok(objeto("firmas", firmas_json(compactacion(&entrada))))
        }
        "guard_block" => Ok(objeto(
            "firmas",
            firmas_json(bloqueo_guard(&bloqueos(payload), sid(payload).as_deref())),
        )),
        "guard_unparsed" => Ok(objeto(
            "n",
            Value::from(bloqueo_no_parsean(&bloqueos(payload), sid(payload).as_deref()) as u64),
        )),
        "guard_first_seen" => Ok(objeto(
            "n",
            Value::from(bloqueo_primera_vez(&bloqueos(payload), sid(payload).as_deref()) as u64),
        )),
        otro => Err(format!("signatures: unknown op {otro:?}")),
    }
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    const OPS: &[&str] = &[
        "repetition",
        "tool_error",
        "turn_error",
        "compaction",
        "guard_block",
        "guard_unparsed",
        "guard_first_seen",
    ];
    let sub = args.first().map(String::as_str).unwrap_or("");
    if !OPS.contains(&sub) {
        return uso();
    }
    let Some(crudo) = tomar(args, "--payload-json") else {
        return uso();
    };
    let payload: Value = match serde_json::from_str(&crudo) {
        Ok(valor) => valor,
        Err(e) => {
            eprintln!("relay signatures: --payload-json is not JSON ({e})");
            return 1;
        }
    };
    match ejecutar_op(sub, &payload) {
        Ok(valor) => {
            println!("{valor}");
            0
        }
        Err(e) => {
            eprintln!("relay signatures: {e}");
            1
        }
    }
}
