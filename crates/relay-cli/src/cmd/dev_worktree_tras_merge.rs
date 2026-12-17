//! `relay dev_worktree tras-merge`: argument parsing over
//! [`relay_engine::tras_merge`].

use relay_engine::tras_merge::{cerrar_tras_merge, cerrar_tras_merge_linea, Merge};
use serde_json::Value;
use std::path::Path;

/// `relay dev_worktree cerrar_tras_merge <root> [--linea X [--pr-head H]] --pedido ID --pr N --sha SHA [--candados-ok M]`.
pub fn run(args: &[String]) -> i32 {
    let f = |n: &str| args.windows(2).find(|w| w[0] == n).map(|w| w[1].as_str());
    let root = match args.get(1) {
        Some(r) => match relay_core::inbox::require_inbox(Path::new(r)) {
            Ok(buzon) => buzon,
            Err(e) => {
                eprintln!("error: {e}");
                return 2;
            }
        },
        None => {
            eprintln!("uso: relay dev_worktree cerrar_tras_merge <root> --pedido ID --pr N --sha SHA [--candados-ok M]");
            return 2;
        }
    };
    let (Some(id), Some(pr), Some(sha)) = (
        f("--pedido"),
        f("--pr").and_then(|p| p.parse().ok()),
        f("--sha"),
    ) else {
        eprintln!("uso: relay dev_worktree cerrar_tras_merge <root> --pedido ID --pr N --sha SHA [--candados-ok M]");
        return 2;
    };
    let candados_ok = f("--candados-ok");
    if let Some(linea) = f("--linea") {
        let m = Merge::nuevo(id, pr, sha, candados_ok);
        return terminar(cerrar_tras_merge_linea(&root, linea, &m, f("--pr-head")));
    }
    let hecho = cerrar_tras_merge(&root, &Merge::nuevo(id, pr, sha, candados_ok));
    terminar(hecho)
}

fn terminar(hecho: Result<Value, String>) -> i32 {
    match &hecho {
        Ok(v) => println!("{v}"),
        Err(e) => eprintln!("error: {e}"),
    }
    2 * i32::from(hecho.is_err())
}
