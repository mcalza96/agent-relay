//! `relay dev_worktree cerrar`: argument parsing over
//! [`relay_engine_motor::cierre`].

use crate::args::{flag, flag_present, posicional};
use relay_engine_motor::cierre::cerrar;
use relay_git::arbol::GitCli;
use serde_json::Value;
use std::path::Path;

pub const USO: &str =
    "uso: relay dev_worktree cerrar <root> --pedido ID --integrado SHA [--sincronizar]";

/// `args` start at `cerrar`.
pub fn run(args: &[String]) -> i32 {
    let con_valor = ["--pedido", "--integrado", "--reporte"];
    let root = posicional(&args[1..], &con_valor);
    let objetivo = flag(args, "--pedido");
    if flag_present(args, "--sin-merge") {
        let (Some(root), Some(id), Some(reporte), None) = (
            root,
            flag(args, "--pedido"),
            flag(args, "--reporte"),
            flag(args, "--integrado"),
        ) else {
            eprintln!("error: --sin-merge exige --pedido y --reporte, y no lleva --integrado");
            return 2;
        };
        let root = match relay_core::inbox::require_inbox(Path::new(&root)) {
            Ok(buzon) => buzon,
            Err(e) => {
                eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
                return 2;
            }
        };
        let r = crate::dev_worktree_sin_merge::cerrar_sin_merge(&root, id, reporte, &GitCli);
        return terminar(args, &root, r);
    }
    let (Some(root), Some(id), Some(sha)) = (root, objetivo, flag(args, "--integrado")) else {
        eprintln!("{USO}");
        return 2;
    };
    let root = match relay_core::inbox::require_inbox(Path::new(&root)) {
        Ok(buzon) => buzon,
        Err(e) => {
            eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
            return 2;
        }
    };
    let sincroniza = flag_present(args, "--sincronizar");
    let resultado = cerrar(&root, id, sha, sincroniza);
    terminar(args, &root, resultado)
}

fn terminar(args: &[String], root: &Path, resultado: Result<Value, String>) -> i32 {
    match resultado {
        Ok(v) => {
            if flag_present(args, "--completo") {
                println!("{v}");
            } else {
                println!("{}", crate::dev_worktree::resumir(v, root));
            }
            // A finished dev may free a machine slot: the projects refused
            // for quota wake at once instead of waiting for their deadline.
            relay_engine_base::lanzador::reintento::despertar_rechazados(
                relay_core::entorno::agent_relay_dir().as_deref(),
            );
            0
        }
        Err(e) => {
            eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
            2
        }
    }
}
