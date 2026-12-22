//! `relay dev_worktree registrar-preview <root> --pedido ID [--pr N]
//! [--sin-preview] [--completo]`: the empty preview record is native
//! (`relay_engine_servicio::registro_preview`).

use crate::args::{flag, flag_present, posicional};
use relay_engine_servicio::registro_preview::registrar_sin_preview;
use relay_git::arbol::GitCli;
use relay_git::github::GhCli;
use serde_json::Value;
use std::path::Path;

fn registrar(root: &Path, args: &[String]) -> Result<Value, String> {
    let pr = flag(args, "--pr")
        .map(|p| p.parse::<u64>())
        .transpose()
        .map_err(|_| "--pr debe ser entero positivo")?;
    let id = flag(args, "--pedido").ok_or("registrar-preview requiere --pedido")?;
    registrar_sin_preview(root, id, pr, &GitCli, &GhCli)
}

pub const USO: &str = "uso: relay dev_worktree registrar-preview <root> --pedido ID";

/// `args` start at `registrar-preview`.
pub fn run(args: &[String]) -> i32 {
    let root = posicional(&args[1..], &["--pedido", "--pr"]);
    let Some(root) = root else {
        eprintln!("{USO}");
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
            if flag_present(args, "--completo") {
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
