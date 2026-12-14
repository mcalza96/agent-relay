//! `relay dev_worktree registrar-preview <root> --pedido ID | --linea L [--pr N]
//! [--sin-preview] [--completo]`: the empty preview record is native
//! (`relay_engine::registro_preview`). `--linea` records it for every live
//! request already integrated into the line.

use crate::args::{flag, flag_present, posicional};
use relay_engine::registro_preview::registrar_sin_preview;
use relay_git::arbol::GitCli;
use relay_git::github::GhCli;
use relay_request::recibos::leer_recibos;
use serde_json::Value;
use std::path::Path;

const FINAL: [&str; 4] = ["closed", "discarded", "superseded", "dropped"];

fn integrada(d: &Value) -> bool {
    match d.get("linea_integrada") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// Live requests of line `nombre` already integrated into it.
pub fn pedidos_de_linea(root: &Path, nombre: &str) -> Vec<String> {
    leer_recibos(root)
        .into_iter()
        .filter(|(_, d)| {
            d.get("linea").and_then(Value::as_str) == Some(nombre)
                && !FINAL.contains(&relay_log::consultas::normalizar(
                    d.get("status").and_then(Value::as_str).unwrap_or(""),
                ))
                && integrada(d)
        })
        .map(|(id, _)| id)
        .collect()
}

fn registrar(root: &Path, args: &[String]) -> Result<Value, String> {
    let pr = flag(args, "--pr")
        .map(|p| p.parse::<u64>())
        .transpose()
        .map_err(|_| "--pr debe ser entero positivo")?;
    let uno = |id: &str| registrar_sin_preview(root, id, pr, &GitCli, &GhCli);
    match (flag(args, "--pedido"), flag(args, "--linea")) {
        (Some(id), None) => uno(id),
        (None, Some(linea)) => pedidos_de_linea(root, linea)
            .iter()
            .map(|id| uno(id))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::from),
        _ => Err("registrar-preview requiere --pedido o --linea (solo uno)".to_string()),
    }
}

/// `args` start at `registrar-preview`.
pub fn run(args: &[String]) -> i32 {
    let root = posicional(&args[1..], &["--pedido", "--linea", "--pr"]);
    let Some(root) = root else {
        eprintln!("uso: relay dev_worktree registrar-preview <root> --pedido ID | --linea L");
        return 2;
    };
    let root = match relay_core::inbox::require_inbox(Path::new(&root)) {
        Ok(buzon) => buzon,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };
    match registrar(&root, args) {
        Ok(v) => {
            if flag_present(args, "--completo") || v.is_array() {
                println!("{v}");
            } else {
                println!("{}", crate::dev_worktree::resumir(v, &root));
            }
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    }
}
