//! The verified launch of a request (RUST-66 B): ports `state._entry`,
//! `_location`, `_binding` and `projects.es_copia_de_skill`. A request
//! counts only with one launch record, its managed worktree, a base and a
//! `dev/<id>` branch (or the retry's PR branch), in the main checkout of
//! the application whose inbox is this one.

use crate::avisos_real::config_de;
use crate::proyeccion::recibos::leer_registro;
use relay_core::ids::PedidoId;
use relay_git::arbol::Git;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// `(directory, branch)` of a request's managed worktree.
#[must_use]
pub fn ubicacion(project: &Path, id: &str) -> (PathBuf, String) {
    let nombre = project.file_name().unwrap_or_default();
    let padre = project.parent().unwrap_or(project);
    (
        padre.join(".scrum-worktrees").join(nombre).join(id),
        format!("dev/{id}"),
    )
}

fn casa() -> PathBuf {
    relay_core::entorno::casa().unwrap_or_else(|| PathBuf::from("/"))
}

fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Whether `ruta` is the installed skill or a gate snapshot of it.
#[must_use]
pub fn es_copia_de_skill(ruta: &Path) -> bool {
    let skill = std::env::var("SCRUM_SKILL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map_or_else(
            || casa().join(".agents/skills/scrum-kanban-agents"),
            PathBuf::from,
        );
    let base = std::env::var("AGENT_RELAY_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .map_or_else(|| casa().join(".agent-relay"), PathBuf::from);
    let objetivo = real(ruta);
    objetivo == real(&skill) || objetivo.starts_with(real(&base.join("skill")))
}

/// The management folder of `project` (`raiz_gestion`): the declared
/// one (`SCRUM_GESTION`, `GESTION` or the config's `gestion`), or itself.
#[must_use]
pub fn gestion_de(project: &Path) -> PathBuf {
    let declarada = std::env::var("SCRUM_GESTION")
        .ok()
        .or_else(|| std::env::var("GESTION").ok())
        .filter(|g| !g.trim().is_empty())
        .or_else(|| config_de(project).gestion);
    match declarada.as_deref() {
        None | Some("" | "." | "./") => project.to_path_buf(),
        Some(g) if Path::new(g).is_absolute() => PathBuf::from(g),
        Some(g) => project.join(g),
    }
}

fn inbox_de(project: &Path) -> PathBuf {
    gestion_de(project).join("inbox")
}

/// `project` must be the application's main checkout and own this inbox.
///
/// A config that cannot be read fails closed naming the broken file: an
/// unreadable config loses the declared gestion and would otherwise fall
/// through to the inbox mismatch below.
pub fn vinculo(root: &Path, project: &Path, git: &dyn Git) -> Result<PathBuf, String> {
    let project = real(project);
    if es_copia_de_skill(&project) {
        return Err(format!(
            "el repo resuelto ({}) es la skill instalada o un snapshot suyo, no la aplicación; \
             encola desde el checkout de la aplicación o con --repo <checkout de la aplicación>",
            project.display()
        ));
    }
    if let Err(broken) = relay_config::proyecto::leer(&project) {
        return Err(broken.to_string());
    }
    let top = git
        .correr(&project, &["rev-parse", "--show-toplevel"])
        .map_err(|e| e.to_string())?;
    let lista = git
        .correr(&project, &["worktree", "list", "--porcelain"])
        .map_err(|e| e.to_string())?;
    let primero = lista
        .lines()
        .find_map(|l| l.strip_prefix("worktree "))
        .unwrap_or_default();
    if real(Path::new(top.trim())) != project || real(Path::new(primero)) != project {
        return Err("project debe ser el checkout principal de la aplicación".to_string());
    }
    if real(&inbox_de(&project)) != real(root) {
        return Err("el buzón no corresponde al proyecto explícito".to_string());
    }
    Ok(project)
}

/// The first `## Files` path that does not exist on the base and is not
/// marked new (`(new)` / `New module`), or `None` when every entry resolves.
///
/// `lanzar` rejects the ticket with it (DELIVER-NATIVE-UNBLOCK C8): a dev
/// cannot start on a ticket pointing at files that are not there. Globs are
/// not verifiable and never block. The project checkout is the base at
/// launch time, so existence is checked in the workdir.
#[must_use]
pub fn files_faltantes(gestion: &Path, project: &Path, ticket: &str) -> Option<String> {
    crate::proyeccion::tickets::archivos_marcados(gestion, project, ticket)
        .into_iter()
        .filter(|(_, nuevo)| !nuevo)
        .map(|(ruta, _)| ruta)
        .filter(|ruta| !ruta.contains(['*', '?', '[']))
        .find(|ruta| !project.join(ruta).exists())
}

fn texto<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

/// The single launch record of `id`, verified.
pub fn entrada(root: &Path, id: &str, git: &dyn Git) -> Result<Value, String> {
    PedidoId::nuevo(id).map_err(|_| "id de pedido inválido".to_string())?;
    let hallados: Vec<Value> = leer_registro(root)
        .into_iter()
        .filter(|e| texto(e, "id") == Some(id))
        .collect();
    let [entry] = hallados.as_slice() else {
        return Err("pedido sin lanzamiento único registrado".to_string());
    };
    let project = Path::new(texto(entry, "project").unwrap_or_default());
    let (esperado, rama) = ubicacion(project, id);
    let administrado = texto(entry, "directory") == esperado.to_str()
        && texto(entry, "base").is_some_and(|b| !b.is_empty());
    let rama_ok =
        texto(entry, "branch").is_some_and(|b| b == rama || Some(b) == texto(entry, "rama_pr"));
    if !administrado || !rama_ok {
        return Err("pedido sin worktree administrado verificable".to_string());
    }
    vinculo(root, project, git)?;
    Ok(entry.clone())
}
