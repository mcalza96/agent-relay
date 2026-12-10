//! The checks of `relay inbox lanzar` before the queue lock (ports the
//! validation half of `launch_queue.lanzar`): names, prompt, harness, the
//! mailbox of the project, the ticket's line and the freeze.

use super::encolar::{real, s, Pedido};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn nombre_ok(t: &str, primero: bool) -> bool {
    !t.is_empty()
        && t.chars()
            .enumerate()
            .all(|(i, c)| c.is_ascii_alphanumeric() || (!(primero && i == 0) && ".-_".contains(c)))
}

pub(crate) fn validar(q: &Pedido) -> Result<(PathBuf, PathBuf), String> {
    if !nombre_ok(q.pm, true) {
        return Err(format!("bad pm '{}'", q.pm));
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
        let adapters = super::comprobar::skill().join("adapters");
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
        let buzon = real(&crate::lanzamiento::gestion_de(&root).join("inbox"));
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
    if crate::lanzamiento::es_copia_de_skill(&project) {
        return Err(format!("el repo resuelto ({}) es la skill instalada o un snapshot suyo, no la aplicación; encola desde el checkout de la aplicación o con --repo <checkout de la aplicación> ({origen})", project.display()));
    }
    // DELIVER-NATIVE-UNBLOCK C8: a ticket whose `## Files` names a path
    // missing on the base and not marked new never launches.
    if let Some(falta) = crate::lanzamiento::files_faltantes(
        root.parent().unwrap_or(&root),
        &project,
        q.ticket,
    ) {
        return Err(format!(
            "lanzar no encola {}: `## Files` nombra {falta}, que no existe en la base y no está marcado nuevo (`(new)` / `New module`)",
            q.ticket
        ));
    }
    if project.as_os_str().is_empty()
        || real(&crate::lanzamiento::gestion_de(&project).join("inbox")) != root
    {
        return Err("indica --repo con el repositorio de aplicación cuyo .agent-relay/local.toml apunta a este buzón".into());
    }
    Ok((prompt, project))
}

pub(crate) fn linea_de(q: &Pedido, root: &Path, project: &Path) -> Result<Option<String>, String> {
    let gestion = root.parent().unwrap_or(root);
    let linea = q.linea.map(str::to_string).or_else(|| {
        crate::proyeccion::datos_ticket(
            gestion,
            &crate::proyeccion::rutas::repo_de(gestion, None),
            q.ticket,
        )
        .1
    });
    let Some(linea) = linea else {
        let r = crate::puente_ficha::plan_sesion_pm(&json!({"root": root, "pm": q.pm}))?;
        if r.get("exigir").and_then(Value::as_bool) == Some(true) {
            let (r, pj) = (root.to_string_lossy(), project.to_string_lossy());
            let alta = format!(
                "{} {}",
                super::real::relay_para(project),
                super::real::cita(&["wake", "--pm", &r, q.pm, "--repo", &pj])
            );
            return Err(format!(
                "{} no tiene sesión registrada en {}. Créala tú, no se le pide al dueño: {alta}",
                q.pm,
                root.join(".pm-sessions.json").display()
            ));
        }
        return Ok(None);
    };
    let ln = relay_request::lineas::leer(root, &linea)?;
    let (pm, lp) = (s(&ln, "pm").unwrap_or(""), s(&ln, "project").unwrap_or(""));
    if pm != q.pm || real(Path::new(lp)) != project {
        return Err(format!("la línea {linea} es de {pm} en {lp}"));
    }
    relay_request::lineas_limpia::exigir_limpia(root, &linea)?;
    Ok(Some(linea))
}

pub(crate) fn congelado(project: &Path, ticket: &str) -> Result<(), String> {
    let gestion = crate::lanzamiento::gestion_de(project);
    let ignorar = crate::proyeccion::cupo::registros_por_linea(project);
    let archivos = crate::proyeccion::datos_ticket(&gestion, project, ticket)
        .0
        .into_iter()
        .filter(|a| !ignorar.contains(a.trim_start_matches("./")))
        .collect();
    match crate::contexto::congelado(
        &crate::contexto::congelamientos(&gestion),
        &archivos,
        ticket,
    ) {
        Some(r) => Err(format!("lanzar no encola {ticket}: {r}")),
        None => Ok(()),
    }
}
