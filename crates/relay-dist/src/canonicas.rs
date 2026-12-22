//! The canonical entries of a project and their check (RUST-91A-LANZADOR
//! L3): ports `dist/install.entries` and the `check=True` half of
//! `install`. The launcher refuses to create a worktree while any entry is
//! stale. Paths that depend on the config (the `relay.pyz` of a binary
//! project, the gestion folder) come from the caller.

use crate::entradas::{entrada_vigente, entrada_vigente_loader_viejo, ruta_loader_vieja};
use std::collections::BTreeMap;
use std::path::Path;

pub use crate::entradas::PUNTERO;
const DEL_PROYECTO: [&str; 2] = ["AGENTS.md", "CLAUDE.md"];

/// `entries(adapters_dir)`: relative path → canonical content, the same
/// map `relay dist install` writes ([`crate::entradas::entries`]). One
/// source: a launcher check that drifts from the installer demands entries
/// the installer never writes (`*.test.js` stubs blocked every consumer
/// launch on 2026-12-14). No `scripts/*.py` shortcuts (INSTALL-SIN-ATAJOS-PY).
#[must_use]
pub fn entradas(adapters: &Path) -> BTreeMap<String, String> {
    crate::entradas::entries(adapters, adapters)
}

/// What the check needs besides the project.
pub struct Instalacion<'a> {
    pub adapters: &'a Path,
    /// `Some(path)` in binary mode (`ruta_binario`).
    pub pyz: Option<&'a Path>,
    pub binario: bool,
    pub gestion: &'a Path,
}

/// `install(project, check=True)`: the stale entries, empty when canonical.
#[must_use]
pub fn errores(project: &Path, i: &Instalacion) -> Vec<String> {
    let mut errores = Vec::new();
    for (rel, contenido) in entradas(i.adapters) {
        let es_proyecto = DEL_PROYECTO.contains(&rel.as_str());
        let mut rutas = vec![project.join(&rel)];
        if let Some(vieja) = ruta_loader_vieja(&rel) {
            rutas.push(project.join(vieja));
        }
        let vigente = rutas.iter().any(|ruta| {
            let Ok(texto) = std::fs::read_to_string(ruta) else {
                return false;
            };
            entrada_vigente(Some(&texto), &contenido, es_proyecto, PUNTERO)
                || entrada_vigente_loader_viejo(&texto, &contenido, es_proyecto, PUNTERO)
        });
        if vigente {
            continue;
        }
        errores.push(rel);
    }
    if i.binario && !i.pyz.is_some_and(Path::is_file) {
        let p = i
            .pyz
            .map_or_else(|| "relay.pyz".into(), |p| p.to_string_lossy().to_string());
        errores.push(format!("{p} (falta: instala con el pyz)"));
    }
    if project.join(".opencode/lib/gestion.js").exists() {
        errores.push(".opencode/lib/gestion.js".into());
    }
    let nombre = i.adapters.file_name().unwrap_or_default();
    let copias = i.gestion.join(nombre);
    let mut pila = vec![copias];
    while let Some(d) = pila.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                pila.push(p);
            } else {
                errores.push(p.to_string_lossy().to_string());
            }
        }
    }
    errores
}

/// Real source of each entry in the skill that is still Python
/// (`installation.ruta_fuente`). `focus` and `archivar` went native in
/// RUST-70-STATUS, `mailbox` in RUST-93B2-HUBS: their sources no longer
/// exist, so they are not compared.
pub const FUENTES: [&str; 1] = ["SKILL.md"];

fn en_commit(project: &Path, sha: &str, rel: &str) -> Option<String> {
    let out = relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(project)
        .args(["show", &format!("{sha}:{rel}")])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn commiteada(rel: &str) -> String {
    format!("la entrada canónica debe estar commiteada en main: {rel}")
}

/// `_validar_base_consumidor`: every canonical entry committed in `main`.
pub fn validar_consumidor(project: &Path, main: &str, adapters: &Path) -> Result<(), String> {
    for (rel, contenido) in entradas(adapters) {
        let es_proyecto = DEL_PROYECTO.contains(&rel.as_str());
        let mut rutas = vec![rel.clone()];
        if let Some(vieja) = ruta_loader_vieja(&rel) {
            rutas.push(vieja);
        }
        let vigente = rutas.iter().any(|ruta| {
            let Some(texto) = en_commit(project, main, ruta) else {
                return false;
            };
            entrada_vigente(Some(&texto), &contenido, es_proyecto, PUNTERO)
                || entrada_vigente_loader_viejo(&texto, &contenido, es_proyecto, PUNTERO)
        });
        if !vigente {
            return Err(commiteada(&rel));
        }
    }
    Ok(())
}

/// `_validar_base_auto_hospedada`: plugins against the base commit, and the
/// installed skill's sources equal to `origin/main` (a skill lagging main is
/// refused, not a mailbox changed in the ticket).
pub fn validar_auto_hospedada(
    project: &Path,
    base: &str,
    main: &str,
    adapters: &Path,
    skill: &Path,
) -> Result<(), String> {
    for (rel, contenido) in entradas(adapters) {
        let texto = en_commit(project, base, &rel);
        if !entrada_vigente(
            texto.as_deref(),
            &contenido,
            DEL_PROYECTO.contains(&rel.as_str()),
            PUNTERO,
        ) {
            return Err(commiteada(&rel));
        }
    }
    for rel in FUENTES {
        let fuente = std::fs::read_to_string(skill.join(rel))
            .map_err(|_| "sin skill instalada no se valida el modo auto-hospedado".to_string())?;
        if en_commit(project, main, rel).unwrap_or_default().trim() != fuente.trim() {
            return Err(format!("la skill está desfasada de origin/main: {rel}"));
        }
    }
    Ok(())
}
