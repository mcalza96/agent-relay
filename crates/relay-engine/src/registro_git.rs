//! The git facts `registrar-pr` reads: revision fetch and the class verdict
//! of the ticket.

use crate::registro_preview::commit;
use relay_config::ruta_ticket;
use relay_git::arbol::Git;
use std::path::Path;

/// Fetches `pull/<pr>/head` when `head` is not local.
pub fn traer_revision(git: &dyn Git, project: &Path, pr: u64, head: &str) -> Result<(), String> {
    if commit(git, project, head).is_ok() {
        return Ok(());
    }
    git.correr(project, &["fetch", "origin", &format!("pull/{pr}/head")])
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub(crate) fn es_epic_rust(gestion: &Path, ticket: &str) -> bool {
    if let Some(r) = ruta_ticket(gestion, ticket) {
        return r
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .is_some_and(|n| n == "epic-rust");
    }
    std::fs::read_to_string(gestion.join("epic-rust/STATUS.md")).is_ok_and(|t| {
        t.lines().any(|l| {
            l.strip_prefix('|')
                .and_then(|r| r.split('|').next())
                .is_some_and(|c| c.trim() == ticket)
        })
    })
}
