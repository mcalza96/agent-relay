//! Native help for `relay dev_worktree`: every live action on its own line,
//! served by the router for a missing or unknown action.

/// Live top-level actions, all native.
const KNOWN: &[&str] = &[
    "aprobar",
    "cerrar",
    "cerrar_tras_merge",
    "descartar",
    "detener",
    "entregar",
    "mergear",
    "registrar-pr",
    "registrar-preview",
    "retener",
    "retirar_restos",
    "retirar_ticket",
    "reubicar",
    "revisar",
    "soltar",
];

/// Native help: every live action on its own line.
const HELP: &str = "\
usage: relay dev_worktree <action> <root> [...]
live actions, one per line:
  aprobar <root> --pr N --sha SHA [--candados-ok M] [--sin-revisores M] [--sin-preview] [--nota T]: approve the PR head of a delivery
  cerrar <root> --pedido ID --integrado SHA: close a delivery
  cerrar_tras_merge <root> --pedido ID --pr N --sha SHA: close after the merge lands
  descartar <root> --pedido ID --causa CAUSA: discard a delivery
  detener <root> --pedido ID: stop a request's dev and keep its delivery
  entregar <root> --pedido ID --commit SHA [--probar]: deliver a commit for a request (--probar runs and records the delivery selection)
  mergear <root> (--pedido ID | --pr N): merge an approved PR
  registrar-pr <root> (--pedido ID | --pedido-propio) --pr N --sha SHA: register a PR
  registrar-preview <root> --pedido ID: register a preview
  retener <root> --pedido ID --motivo M: hold a delivery
  retirar_ticket <root> --ticket T --causa CAUSA: withdraw a ticket
  retirar_restos <root> --directorio DIR: withdraw leftover paths
  reubicar <root> --pedido ID [--continuar|--abortar]: rebase a delivery
  revisar <id> ok|devuelve [--motivo M] [--causa CAUSA] [--root R]: record the reviewer verdict
  soltar <root> --pedido ID: release a held delivery
";

/// True when `args` names a live action. The router prints the native help
/// for anything else.
pub fn is_known(args: &[String]) -> bool {
    match args.first().map(String::as_str) {
        None => false,
        Some(action) => KNOWN.contains(&action),
    }
}

/// Native help: every live action on its own line.
pub fn help() -> &'static str {
    HELP
}

/// The usage line the named action itself prints on a malformed
/// invocation (same text, stderr/exit 2), for the central dispatch to
/// answer `--help` with, before any router runs. `None` when `args`
/// names no known action: the caller falls back to [`help`].
pub fn usage(args: &[String]) -> Option<String> {
    let accion = args.first().map(String::as_str)?;
    let texto = match accion {
        "aprobar" => crate::dev_worktree_aprobar::USO.to_string(),
        "cerrar" => crate::dev_worktree_cerrar::USO.to_string(),
        "cerrar_tras_merge" => crate::dev_worktree_tras_merge::USO.to_string(),
        "descartar" => relay_log::discard_usage(),
        "detener" => crate::dev_worktree_descartar::USO_DETENER.to_string(),
        "entregar" => crate::dev_worktree_entregar::USO.to_string(),
        "mergear" => crate::dev_worktree_mergear::USO.to_string(),
        "migrar-descartes" => crate::dev_worktree_migrar_descartes::USO.to_string(),
        "registrar-pr" => crate::dev_worktree_registrar::USO.to_string(),
        "registrar-preview" => crate::dev_worktree_preview::USO.to_string(),
        "reubicar" => crate::dev_worktree_reubicar::USO.to_string(),
        "retener" | "soltar" => crate::dev_worktree::uso(accion),
        "retirar_ticket" | "retirar_restos" => crate::dev_worktree_retirar_ticket::uso(),
        "revisar" => crate::dev_worktree_revisar::uso(),
        _ => return None,
    };
    Some(texto)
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
    fn every_known_action_has_its_usage() {
        for action in KNOWN {
            let args = vec![(*action).to_string()];
            let uso = super::usage(&args);
            assert!(uso.is_some(), "{action}");
            assert!(
                uso.expect("usage").contains(action),
                "{action}: {}",
                super::usage(&args).unwrap_or_default()
            );
        }
        assert!(super::usage(&v(&["noexiste"])).is_none());
        assert!(super::usage(&v(&[])).is_none());
    }

    #[test]
    fn unknown_actions_are_not_known() {
        assert!(!super::is_known(&v(&["noexiste"])));
        assert!(!super::is_known(&[]));
    }
}
