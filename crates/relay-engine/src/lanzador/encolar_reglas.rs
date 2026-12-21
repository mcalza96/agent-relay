//! The checks of `relay inbox lanzar` before the queue lock (ports the
//! validation half of `launch_queue.lanzar`): names, prompt, harness, the
//! mailbox of the project and the freeze.

use crate::lanzador::encolar::{real, Pedido};
use std::path::{Path, PathBuf};

fn nombre_ok(t: &str, primero: bool) -> bool {
    !t.is_empty()
        && t.chars()
            .enumerate()
            .all(|(i, c)| c.is_ascii_alphanumeric() || (!(primero && i == 0) && ".-_".contains(c)))
}

pub(crate) fn validar(q: &Pedido) -> Result<(PathBuf, PathBuf), String> {
    if let Some(pm) = q.pm {
        if !nombre_ok(pm, true) {
            return Err(format!("bad pm '{pm}'"));
        }
    }
    if !nombre_ok(q.ticket, false) {
        return Err(format!("bad ticket '{}'", q.ticket));
    }
    if let Some(sha) = q.retry_sha.filter(|s| !s.is_empty()) {
        let hex = (7..=40).contains(&sha.len()) && sha.chars().all(|c| c.is_ascii_hexdigit());
        if !hex {
            return Err("se requiere un SHA de commit para --retry".to_string());
        }
    }
    let crudo = q.prompt.replacen(
        '~',
        &relay_core::entorno::casa()
            .unwrap_or_default()
            .to_string_lossy(),
        1,
    );
    let prompt = std::path::absolute(&crudo).map_err(|e| e.to_string())?;
    if !prompt.is_file() {
        return Err(format!("prompt not found: {}", prompt.display()));
    }
    if let Some(h) = q.harness {
        let adapters = crate::lanzador::comprobar::skill().join("adapters");
        if !relay_dist::entradas::adapter_mark(&adapters.join(h)).is_file() || h.contains('/') {
            return Err(format!("harness invalido '{h}': usa el nombre de un adapter registrado o nada para el del servicio"));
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
    if relay_engine_base::lanzamiento::es_copia_de_skill(&project) {
        return Err(format!("el repo resuelto ({}) es la skill instalada o un snapshot suyo, no la aplicación; encola desde el checkout de la aplicación o con --repo <checkout de la aplicación> ({origen})", project.display()));
    }
    // The gestion is a git checkout too: run from its cwd without --repo it
    // resolves as the project and the dev reads no [roles.dev] (12-12:
    // NR-ENGINE-DESPERTAR/TEXTO blocked on harness '').
    if root.parent().is_some_and(|g| real(g) == project) {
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

/// The PM a request names must have a registered session when the project
/// asks for one: the launcher wakes it when the dev finishes.
pub(crate) fn exigir_sesion_pm(q: &Pedido, root: &Path, project: &Path) -> Result<(), String> {
    let Some(pm) = q.pm else {
        return Ok(());
    };
    if !relay_engine_base::vida_lecturas::sesion_pm_exigida(root, pm)? {
        return Ok(());
    }
    let (r, pj) = (root.to_string_lossy(), project.to_string_lossy());
    let alta = format!(
        "{} {}",
        crate::lanzador::real::relay_para(project),
        crate::lanzador::real::cita(&["wake", "--pm", &r, pm, "--repo", &pj])
    );
    Err(format!(
        "{pm} no tiene sesión registrada en {}. Créala tú, no se le pide al dueño: {alta}",
        root.join(".pm-sessions.json").display()
    ))
}

pub(crate) fn congelado(_project: &Path, _ticket: &str) -> Result<(), String> {
    Ok(())
}
