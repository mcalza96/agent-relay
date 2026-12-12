//! Native help for `relay dev_worktree` (DW-AYUDA-NATIVOS): every live action
//! on its own line, served by the native router for a missing or unknown
//! action instead of the Python usage.
//!
//! Live set verified with `git grep` on `is_native`/`run` in
//! `crates/relay-cli/src/cmd/dev_worktree*.rs`; every action is native
//! since PY-RESIDUO-WORKTREE deleted `scripts/cli/dev_worktree.py`
//! (`entregar` went native in RUST-ENTREGAR-NATIVO).

use crate::dev_worktree::NATIVAS;

/// Live top-level actions: the native ones plus none still in Python
/// (`entregar` went native in RUST-ENTREGAR-NATIVO).
const KNOWN: &[&str] = &[
    "aprobar",
    "cerrar",
    "cerrar_tras_merge",
    "descartar",
    "entregar",
    "fusionar",
    "integrar",
    "linea",
    "mergear",
    "registrar-pr",
    "registrar-preview",
    "retener",
    "retirar_restos",
    "retirar_ticket",
    "retocar",
    "reubicar",
    "revisar",
    "soltar",
];

/// Native help: every live action on its own line.
const HELP: &str = "\
usage: relay dev_worktree <action> <root> [...]
live actions, one per line:
  aprobar <root> --pr N --sha SHA: approve the PR head of a delivery
  cerrar <root> (--pedido ID | --linea X) --integrado SHA: close a delivery or a line
  cerrar_tras_merge <root> --pedido ID --pr N --sha SHA: close after the merge lands
  descartar <root> --pedido ID --causa CAUSA: discard a delivery
  entregar <root> --pedido ID --commit SHA: deliver a commit for a request
  fusionar <root> --project P --pr N --head H: run the merge chain of one PR
  integrar <root> --pedido ID: integrate a delivery
  linea abrir <root> --linea L --pm P --repo R: open a line worktree
  linea descartar <root> --linea L --motivo M: discard a line
  linea podar-remotas <root>: prune remote line branches
  linea sincronizar <root> --linea L: sync a line
  mergear <root> (--pedido ID | --pr N): merge an approved PR
  registrar-pr <root> (--pedido ID | --linea L) --pr N --sha SHA: register a PR
  registrar-preview <root> (--pedido ID | --linea L): register a preview
  retener <root> --pedido ID --motivo M: hold a delivery
  retirar_ticket <root> --ticket T --causa CAUSA: withdraw a ticket
  retirar_restos <root> --directorio DIR: withdraw leftover paths
  retocar <root> --pedido ID: retouch a delivery
  reubicar <root> --pedido ID [--continuar|--abortar]: rebase a delivery
  revisar <id> ok|devuelve [--root R]: record the reviewer verdict
  soltar <root> --pedido ID: release a held delivery
";

/// True when `args` names a live action (native or still routed to Python).
/// The router prints the native help for anything else.
pub fn is_known(args: &[String]) -> bool {
    match args.first().map(String::as_str) {
        None => false,
        Some("linea") => args.get(1).is_some_and(|op| NATIVAS.contains(&op.as_str())),
        Some(action) => KNOWN.contains(&action),
    }
}

/// Native help: every live action on its own line.
pub fn help() -> &'static str {
    HELP
}

#[cfg(test)]
mod tests {
    use super::{HELP, KNOWN};

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn every_known_action_has_its_own_help_line() {
        for action in KNOWN {
            let line = HELP
                .lines()
                .find(|l| l.split_whitespace().next() == Some(*action));
            assert!(line.is_some(), "{action}");
        }
    }

    #[test]
    fn unknown_actions_are_not_known() {
        assert!(!super::is_known(&v(&["noexiste"])));
        assert!(!super::is_known(&v(&["linea", "noexiste"])));
        assert!(!super::is_known(&[]));
    }
}
