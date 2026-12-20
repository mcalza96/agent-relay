//! `relay dev_worktree retocar <root> --pedido ID`: the PM's mechanical
//! fix-up in the request's worktree (`relay_engine_base::retoque::aplicar`:
//! `[retoque] comandos`, commit with the `Retoque: <pedido>` trailer). The
//! new head is delivered again through the request's own `dev_worktree entregar`.

use crate::args::{flag, posicional};
use relay_core::json::texto;
use relay_engine_base::retoque;
use relay_git::arbol::GitCli;
use std::path::PathBuf;

/// CLI entry: `args` start at `retocar`.
pub fn run(args: &[String]) -> i32 {
    let root = posicional(&args[1..], &["--pedido"]);
    let pedido = flag(args, "--pedido");
    let (Some(root), Some(id)) = (root, pedido) else {
        eprintln!("uso: relay dev_worktree retocar <root> --pedido ID");
        return 2;
    };
    let root = match relay_core::inbox::require_inbox(std::path::Path::new(&root)) {
        Ok(buzon) => buzon,
        Err(e) => {
            eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
            return 2;
        }
    };
    match retoque::aplicar(&root, id, &GitCli) {
        Ok(v) => {
            let head = texto(&v, "commit");
            let dir = v
                .get("directory")
                .and_then(|d| d.as_str())
                .map(PathBuf::from);
            match dir {
                Some(dir) => {
                    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("relay"));
                    retoque::entregar_con(&exe, &root, id, head, &dir)
                }
                None => {
                    eprintln!("error: retocar sin worktree verificado");
                    2
                }
            }
        }
        Err(e) => {
            eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
            2
        }
    }
}
