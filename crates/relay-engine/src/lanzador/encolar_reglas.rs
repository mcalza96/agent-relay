//! The checks of `relay inbox lanzar` before the queue lock (ports the
//! validation half of `launch_queue.lanzar`): names, prompt, harness and
//! the mailbox of the project.

use crate::lanzador::encolar::{real, Pedido};
use std::path::{Path, PathBuf};

fn nombre_ok(t: &str, primero: bool) -> bool {
    !t.is_empty()
        && t.chars()
            .enumerate()
            .all(|(i, c)| c.is_ascii_alphanumeric() || (!(primero && i == 0) && ".-_".contains(c)))
}

pub(crate) fn validar(
    q: &Pedido,
    git: &dyn relay_git::arbol::Git,
) -> Result<(PathBuf, PathBuf), String> {
    if !nombre_ok(q.ticket, false) {
        return Err(format!("bad ticket '{}'", q.ticket));
    }
    if let Some(sha) = q.retry_sha.filter(|s| !s.is_empty()) {
        let hex = (7..=40).contains(&sha.len()) && sha.chars().all(|c| c.is_ascii_hexdigit());
        if !hex {
            return Err("se requiere un SHA de commit para --retry".to_string());
        }
    }
    // Only a leading `~` expands: `~` alone or `~/…` (and `~\…` with the
    // Windows separator). A `~` anywhere else — as in an 8.3 short
    // directory name — is literal, like the prefix expansion elsewhere.
    let casa = relay_core::entorno::casa().unwrap_or_default();
    let crudo = if q.prompt == "~" {
        casa
    } else if let Some(resto) = q
        .prompt
        .strip_prefix("~/")
        .or_else(|| q.prompt.strip_prefix("~\\"))
    {
        casa.join(resto)
    } else {
        PathBuf::from(q.prompt)
    };
    let prompt = std::path::absolute(&crudo).map_err(|e| e.to_string())?;
    if !prompt.is_file() {
        return Err(format!("prompt not found: {}", prompt.display()));
    }
    if let Some(h) = q.harness {
        let adapters = crate::lanzador::comprobar::skill().join("adapters");
        if !relay_dist::entradas::adapter_mark(&adapters.join(h)).is_file() || h.contains('/') {
            let disponibles: Vec<String> = relay_engine_base::firmante::harnesses(&adapters)
                .into_iter()
                .map(|a| a.nombre)
                .collect();
            return Err(format!(
                "harness invalido '{h}': available: {}; omit --harness to use the project's",
                disponibles.join(", ")
            ));
        }
    }
    let root = real(q.root);
    let es_gestion = root.file_name().is_some_and(|n| n != "inbox")
        && (root.join("inbox").is_dir()
            || root.join(".agent-relay").is_dir()
            || root.join(".git").exists());
    if es_gestion {
        let buzon = real(&relay_config::gestion_declarada(&root).join("inbox"));
        return Err(format!(
            "{} es el proyecto, no el buzón; ¿quisiste decir {}?",
            q.root.display(),
            buzon.display()
        ));
    }
    if !root.is_dir() {
        return Err(format!("no existe el buzón {}", q.root.display()));
    }
    let origen = if q.project.is_some() {
        "resuelto desde --repo"
    } else {
        "resuelto desde el cwd (sin --repo)"
    };
    let project = match q.project {
        Some(p) => p.to_string(),
        None => relay_git::arbol::Git::correr(
            &relay_git::arbol::GitCli,
            Path::new("."),
            &["rev-parse", "--show-toplevel"],
        )
        .unwrap_or_default(),
    };
    let project = if project.is_empty() {
        PathBuf::new()
    } else {
        real(Path::new(&project))
    };
    if relay_engine_base::lanzamiento::es_copia_de_skill(&project, git) {
        return Err(format!("el repo resuelto ({}) es la skill instalada o un snapshot suyo, no la aplicación; encola desde el checkout de la aplicación o con --repo <checkout de la aplicación> ({origen})", project.display()));
    }
    // The gestion is a git checkout too: run from its cwd without --repo it
    // resolves as the project and the dev reads no [roles.dev] (12-12:
    // NR-ENGINE-DESPERTAR/TEXTO blocked on harness '').
    if root.parent().is_some_and(|g| real(g) == project) {
        // The resolved repo already is the application checkout (it carries
        // its `.agent-relay/` tree): suggesting `--repo` again loops, and
        // the real fix is declaring an external gestion instead of the
        // default `<repo>/inbox` nested in the checkout.
        if project.join(".agent-relay").is_dir() {
            return Err(format!(
                "el buzón ({}) está anidado dentro del repo resuelto ({}), que ya es el checkout de la aplicación: {} ({origen})",
                root.display(),
                project.display(),
                relay_core::inbox::arreglo_gestion_anidada(Some(&project))
            ));
        }
        return Err(format!(
            "el repo resuelto ({}) es la gestión, no la aplicación; usa --repo <checkout de la aplicación> ({origen})",
            project.display()
        ));
    }
    if project.as_os_str().is_empty()
        || real(&relay_config::gestion_declarada(&project).join("inbox")) != root
    {
        return Err("indica --repo con el repositorio de aplicación cuyo .agent-relay/local.toml apunta a este buzón".into());
    }
    Ok((prompt, project))
}
