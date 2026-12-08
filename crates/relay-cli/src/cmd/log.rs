//! `relay log import [--seco] [--inbox DIR]` (RUST-21).
//!
//! Brings receipts, signatures and the gate book into the event log.
//! `--seco` only reports: it creates and writes no database.

use relay_core::entorno::{Entorno, Sistema};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn usage() -> i32 {
    eprintln!("usage: relay log import [--seco] [--inbox DIR]");
    2
}

fn take(args: &[String], flag: &str) -> Option<String> {
    let mut i = 0;
    while i + 1 < args.len() {
        if args[i] == flag {
            return Some(args[i + 1].clone());
        }
        i += 1;
    }
    None
}

fn root(args: &[String]) -> PathBuf {
    if let Some(dir) = take(args, "--inbox") {
        return relay_core::inbox::resolve_inbox(Path::new(&dir));
    }
    let sistema = Sistema;
    let raw = sistema
        .var("RELAY_INBOX")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    relay_core::inbox::resolve_inbox(&raw)
}

/// `0` on import (or dry run), `1` on failure, `2` on misuse.
pub fn run(args: &[String]) -> i32 {
    // RUST-67: modo puente para `core.records` (`--payload-json` con `op`).
    if args.iter().any(|a| a == "--payload-json") {
        return puente(args);
    }
    if args.first().map(String::as_str) == Some("verify") {
        return crate::verify::run(&args[1..]);
    }
    if args.first().map(String::as_str) != Some("import") {
        return usage();
    }
    let root = root(args);
    let resultado = if args.iter().any(|a| a == "--seco") {
        relay_log::importar_seco(&root)
    } else {
        let ruta = relay_log::ruta_db(&root);
        match relay_log::conectar(&ruta) {
            Ok(mut base) => relay_log::importar(&mut base, &root),
            Err(e) => {
                eprintln!("relay log import: no database ({e})");
                return 1;
            }
        }
    };
    match resultado {
        Ok(informe) => {
            print!("{}", informe.a_texto());
            0
        }
        Err(e) => {
            eprintln!("relay log import: {e}");
            1
        }
    }
}

/// `relay log --payload-json {"op":OP,"inbox":DIR,...}` (RUST-67, puente).
///
/// `core.records.pedidos_de_pr` delega aqui: misma API, SQL sobre la
/// proyeccion en vez de barrer el `.lanzar`. Sin base, error (el llamador
/// Python repone con los archivos).
fn uso_puente() -> i32 {
    eprintln!(
        "uso: relay log --payload-json \
         {{\"op\":\"consultas.pedidos_de_pr|consultas.vivos|consultas.por_linea\",\
         \"inbox\":DIR[,\"pr\":N]}}"
    );
    2
}

pub fn puente(args: &[String]) -> i32 {
    let Some(indice) = args.iter().position(|a| a == "--payload-json") else {
        return uso_puente();
    };
    let Some(crudo) = args.get(indice + 1) else {
        return uso_puente();
    };
    let carga: Value = match serde_json::from_str(crudo) {
        Ok(valor) => valor,
        Err(e) => {
            eprintln!("relay log: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    let op = carga.get("op").and_then(Value::as_str).unwrap_or("");
    let raw = PathBuf::from(carga.get("inbox").and_then(Value::as_str).unwrap_or("."));
    let raiz = relay_core::inbox::resolve_inbox(&raw);
    let base = match relay_log::conectar(&relay_log::ruta_db(&raiz)) {
        Ok(base) => base,
        Err(e) => {
            eprintln!("relay log {op}: sin base ({e})");
            return 1;
        }
    };
    let salida: Value = match op {
        "consultas.pedidos_de_pr" => {
            let Some(pr) = carga.get("pr").and_then(Value::as_i64) else {
                return uso_puente();
            };
            match relay_log::pedidos_de_pr(&base, pr) {
                Ok(ids) => serde_json::json!({"ids": ids}),
                Err(e) => {
                    eprintln!("relay log {op}: {e}");
                    return 1;
                }
            }
        }
        "consultas.vivos" => match relay_log::vivos(&base) {
            Ok(ids) => serde_json::json!({"ids": ids}),
            Err(e) => {
                eprintln!("relay log {op}: {e}");
                return 1;
            }
        },
        "consultas.por_linea" => match relay_log::por_linea(&base) {
            Ok(grupos) => serde_json::json!({"por_linea": grupos}),
            Err(e) => {
                eprintln!("relay log {op}: {e}");
                return 1;
            }
        },
        _ => {
            return uso_puente();
        }
    };
    match serde_json::to_string(&salida) {
        Ok(texto) => {
            println!("{texto}");
            0
        }
        Err(e) => {
            eprintln!("relay log {op}: no serializa ({e})");
            1
        }
    }
}
