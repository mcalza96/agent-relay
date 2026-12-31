//! The verified launch of a request: one launch record, its managed
//! worktree, a base and a `dev/<id>` branch (or the retry's PR branch),
//! in the main checkout of the application whose inbox is this one.

use relay_core::ids::PedidoId;
use relay_core::json::texto_opt;
use relay_git::arbol::Git;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// `(directory, branch)` of a request's managed worktree: the legacy
/// folder while it exists on disk, otherwise the new one under the
/// machine registry dir ([`relay_core::fs::worktree_dir`], the single
/// owner of that answer).
#[must_use]
pub fn ubicacion(project: &Path, id: &str) -> (PathBuf, String) {
    (
        relay_core::fs::worktree_dir(project, id),
        format!("dev/{id}"),
    )
}

fn real(p: &Path) -> PathBuf {
    relay_core::fs::canonical(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Whether `ruta` (already canonicalized by [`real`]) is the git toplevel
/// and the first entry of `git worktree list`: the main checkout, not a
/// linked worktree or a subdirectory of one.
fn es_checkout_principal(ruta: &Path, git: &dyn Git) -> Result<bool, String> {
    let top = git
        .correr(ruta, &["rev-parse", "--show-toplevel"])
        .map_err(|e| e.to_string())?;
    let lista = git
        .correr(ruta, &["worktree", "list", "--porcelain"])
        .map_err(|e| e.to_string())?;
    let primero = lista
        .lines()
        .find_map(|l| l.strip_prefix("worktree "))
        .unwrap_or_default();
    Ok(real(Path::new(top.trim())) == ruta && real(Path::new(primero)) == ruta)
}

/// Whether `ruta` is the installed skill or a gate snapshot of it.
///
/// The one exemption: the installed skill reached `ruta` through a symlink
/// (the dev/dogfood layout, where the skill is installed as a link to the
/// source checkout) and `ruta` is that checkout's main worktree, verified
/// with `git`. The exemption is by checkout identity, never by path form:
/// a real installed copy, a snapshot under the machine dir, a linked
/// worktree and a subdirectory all stay rejected.
#[must_use]
pub fn es_copia_de_skill(ruta: &Path, git: &dyn Git) -> bool {
    let skill = relay_core::fs::skill_dir();
    let base = std::env::var("AGENT_RELAY_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .map_or_else(
            || {
                relay_core::entorno::casa()
                    .unwrap_or_else(|| PathBuf::from("/"))
                    .join(".agent-relay")
            },
            PathBuf::from,
        );
    let objetivo = real(ruta);
    if objetivo.starts_with(real(&base.join("skill"))) {
        return true;
    }
    if objetivo != real(&skill) {
        return false;
    }
    let es_symlink = std::fs::symlink_metadata(&skill).is_ok_and(|m| m.file_type().is_symlink());
    !(es_symlink && es_checkout_principal(&objetivo, git).unwrap_or(false))
}

/// `project` must be the application's main checkout and own this inbox.
///
/// A config that cannot be read fails closed naming the broken file: an
/// unreadable config loses the declared gestion and would otherwise fall
/// through to the inbox mismatch below.
pub fn vinculo(root: &Path, project: &Path, git: &dyn Git) -> Result<PathBuf, String> {
    let project = real(project);
    if es_copia_de_skill(&project, git) {
        return Err(format!(
            "el repo resuelto ({}) es la skill instalada o un snapshot suyo, no la aplicación; \
             encola desde el checkout de la aplicación o con --repo <checkout de la aplicación>",
            project.display()
        ));
    }
    if let Err(broken) = relay_config::proyecto::leer(&project) {
        return Err(broken.to_string());
    }
    if !es_checkout_principal(&project, git)? {
        return Err("project debe ser el checkout principal de la aplicación".to_string());
    }
    if real(&relay_config::inbox_de(&project)) != real(root) {
        return Err("el buzón no corresponde al proyecto explícito".to_string());
    }
    Ok(project)
}

/// The single launch record of `id`, verified.
pub fn entrada(root: &Path, id: &str, git: &dyn Git) -> Result<Value, String> {
    PedidoId::nuevo(id).map_err(|_| "id de pedido inválido".to_string())?;
    let hallados: Vec<Value> = relay_log::launches_at(root)
        .into_iter()
        .filter(|e| texto_opt(e, "id") == Some(id))
        .collect();
    let [entry] = hallados.as_slice() else {
        return Err("pedido sin lanzamiento único registrado".to_string());
    };
    let project = Path::new(texto_opt(entry, "project").unwrap_or_default());
    let (_, rama) = ubicacion(project, id);
    // A request born in the legacy root stays verified there even after
    // its folder was retired: `ubicacion` only answers the legacy folder
    // while it exists on disk, so accept `<root>/<id>` for every root.
    let directory = texto_opt(entry, "directory");
    let administrado = relay_core::fs::worktrees_roots(project)
        .iter()
        .any(|root| directory == root.join(id).to_str())
        && texto_opt(entry, "base").is_some_and(|b| !b.is_empty());
    let rama_ok = texto_opt(entry, "branch")
        .is_some_and(|b| b == rama || Some(b) == texto_opt(entry, "rama_pr"));
    if !administrado || !rama_ok {
        return Err("pedido sin worktree administrado verificable".to_string());
    }
    vinculo(root, project, git)?;
    Ok(entry.clone())
}

#[cfg(test)]
mod tests {
    use super::ubicacion;

    #[test]
    #[allow(clippy::unwrap_used)]
    fn a_new_request_is_born_in_the_registry_dir_and_an_old_one_stays_in_the_legacy_dir() {
        let dir = tempfile::tempdir().unwrap();
        let casa = dir.path().join("casa");
        let previo = std::env::var_os("AGENT_RELAY_DIR");
        std::env::set_var("AGENT_RELAY_DIR", &casa);
        let proyecto = dir.path().join("app");
        std::fs::create_dir_all(&proyecto).unwrap();
        let (nueva, rama) = ubicacion(&proyecto, "pedido-nuevo");
        assert_eq!(nueva, casa.join("worktrees/app/pedido-nuevo"));
        assert_eq!(rama, "dev/pedido-nuevo");
        // A request whose worktree already stands in the legacy dir
        // keeps that folder: it delivers, relocates and closes there.
        let vieja = dir.path().join(".scrum-worktrees/app/pedido-viejo");
        std::fs::create_dir_all(&vieja).unwrap();
        let (ubicada, _) = ubicacion(&proyecto, "pedido-viejo");
        assert_eq!(ubicada, vieja);
        match previo {
            Some(v) => std::env::set_var("AGENT_RELAY_DIR", v),
            None => std::env::remove_var("AGENT_RELAY_DIR"),
        }
    }
}
