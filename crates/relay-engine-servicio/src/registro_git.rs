//! The git fact `registrar-pr` reads: the revision fetch.

use crate::registro_preview::commit;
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
