//! `relay dev_worktree retocar <root> --pedido ID` (PM-MECHANICAL-BY-CODE 3):
//! the PM's mechanical fix-up in the request's worktree. The fix-up itself
//! (`relay_engine::retoque::aplicar`: `[retoque] comandos`, commit with the
//! `Retoque: <pedido>` trailer) runs here; the new head is delivered again
//! through the request's own `dev_worktree entregar`.

use relay_engine::retoque;
use relay_git::arbol::GitCli;
use std::path::PathBuf;

/// CLI entry: `args` start at `retocar`.
pub fn run(args: &[String]) -> i32 {
    let root = args
        .iter()
        .enumerate()
        .skip(1)
        .find_map(|(i, a)| (!a.starts_with("--") && args[i - 1] != "--pedido").then_some(a));
    let pedido = args
        .windows(2)
        .find(|w| w[0] == "--pedido")
        .map(|w| w[1].as_str());
    let (Some(root), Some(id)) = (root, pedido) else {
        eprintln!("uso: relay dev_worktree retocar <root> --pedido ID");
        return 2;
    };
    let root = std::path::absolute(root).unwrap_or_else(|_| PathBuf::from(root));
    match retoque::aplicar(&root, id, &GitCli) {
        Ok(v) => {
            let head = v.get("commit").and_then(|c| c.as_str()).unwrap_or("");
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
            eprintln!(
                "error: {e}\nNo retires manualmente la entrega. Usa el inbox registrado y \
                 conserva el error completo (sin ocultarlo con tail)."
            );
            2
        }
    }
}
