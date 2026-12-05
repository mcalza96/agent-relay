//! `gate_cola` ops backed by the `git` CLI (RUST-42).
//!
//! Pure-row ops live in [`super::gate_cola`]; everything here shells out
//! through `relay-git` (D4) and answers the typed errors the bridge raises.
//! File locks, spawning, clocks and thresholds stay caller-side.
#![forbid(unsafe_code)]

use crate::gate_cola::{fallar, responder, texto};
use relay_git::{GitCli, VistaPr};
use serde_json::{json, Value};
use std::path::PathBuf;

fn git_repo(payload: &Value) -> (GitCli, PathBuf) {
    (
        GitCli,
        PathBuf::from(texto(payload.get("project")).unwrap_or_default()),
    )
}

/// Runs a `relay-git` op and answers: `Conflicto`/`MainAvanzo` typed, rest `ValueError`.
fn git_ok<T>(r: Result<T, relay_git::Error>, ok: impl FnOnce(T) -> Value) -> i32 {
    match r {
        Ok(v) => responder(ok(v)),
        Err(relay_git::Error::Conflicto { main, head }) => {
            responder(json!({"error": "Conflicto", "main": main, "head": head}))
        }
        Err(relay_git::Error::MainAvanzo { fusion }) => {
            responder(json!({"error": "MainAvanzo", "fusion": fusion}))
        }
        Err(e) => responder(json!({"error": "ValueError", "mensaje": e.to_string()})),
    }
}

fn vista_de(payload: &Value) -> Result<VistaPr, String> {
    serde_json::from_value(payload.get("vista").cloned().unwrap_or(Value::Null))
        .map_err(|e| format!("vista: {e}"))
}

/// Serves one git-backed bridge op; the decided JSON goes to stdout.
pub fn despachar(op: &str, payload: &Value) -> i32 {
    match op {
        "fusion.message" => {
            let vista = match vista_de(payload) {
                Ok(v) => v,
                Err(e) => return fallar(e),
            };
            let dueno = texto(payload.get("dueno")).unwrap_or_default();
            let numero = payload.get("numero").and_then(Value::as_u64).unwrap_or(0);
            responder(json!({"mensaje": relay_git::mensaje_fusion(&dueno, numero, &vista)}))
        }
        "fusion.same" => {
            let (git, repo) = git_repo(payload);
            let a = texto(payload.get("a")).unwrap_or_default();
            let b = texto(payload.get("b")).unwrap_or_default();
            let main = texto(payload.get("main"));
            responder(
                json!({"misma": relay_git::misma_fusion(&git, &repo, &a, &b, main.as_deref())}),
            )
        }
        "fusion.temporal" => {
            let (git, repo) = git_repo(payload);
            let main = texto(payload.get("main")).unwrap_or_default();
            let head = texto(payload.get("head")).unwrap_or_default();
            let numero = payload.get("numero").and_then(Value::as_u64).unwrap_or(0);
            let mensaje = texto(payload.get("mensaje"));
            git_ok(
                relay_git::fusion_temporal(&git, &repo, &main, &head, numero, mensaje.as_deref()),
                |(arbol, f)| json!({"arbol": arbol.as_str(), "fusion": f.as_str()}),
            )
        }
        "fusion.build" => {
            let (git, repo) = git_repo(payload);
            let main = texto(payload.get("main")).unwrap_or_default();
            let head = texto(payload.get("head")).unwrap_or_default();
            let numero = payload.get("numero").and_then(Value::as_u64).unwrap_or(0);
            let vista = match vista_de(payload) {
                Ok(v) => v,
                Err(e) => return fallar(e),
            };
            git_ok(
                relay_git::fusion(&git, &repo, &main, &head, numero, &vista),
                |f| json!({"fusion": f}),
            )
        }
        "fusion.bring_main" => {
            let (git, repo) = git_repo(payload);
            git_ok(
                relay_git::traer_main(&git, &repo),
                |main| json!({"main": main}),
            )
        }
        "fusion.push" => {
            let (git, repo) = git_repo(payload);
            let fusion = texto(payload.get("fusion")).unwrap_or_default();
            let main = texto(payload.get("main")).unwrap_or_default();
            git_ok(
                relay_git::empujar(&git, &repo, &fusion, &main),
                |()| json!({"ok": true}),
            )
        }
        "origin.owner" => {
            let (git, repo) = git_repo(payload);
            responder(json!({"dueno": relay_git::fusion::dueno_de_origen(&git, &repo)}))
        }
        _ => {
            eprintln!("relay gate_cola: op desconocida ({op})");
            2
        }
    }
}
