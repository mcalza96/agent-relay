//! The canonical entries of a project and their check (RUST-91A-LANZADOR
//! L3): ports `dist/install.entries` and the `check=True` half of
//! `install`. The launcher refuses to create a worktree while any entry is
//! stale. The gestion folder comes from the caller.

use crate::entradas::{
    entrada_vigente, entrada_vigente_loader_viejo, is_old_pointer_plugin, ruta_loader_vieja,
    LOADER_VIEJO,
};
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

/// Every file the launcher demands committed in `main` before it can
/// take a ticket: the keys of [`entradas`]. This is the single shared
/// list — `validar_consumidor`/`validar_auto_hospedada` below decide
/// from [`entradas`], whose keys are exactly this list, and `relay
/// setup --check`'s `config-committed` row guards exactly these
/// paths (plus the config and generated tree setup itself writes),
/// so the row can never demand less than the launcher.
#[must_use]
pub fn archivos_exigidos(adapters: &Path) -> Vec<String> {
    entradas(adapters).keys().cloned().collect()
}

/// What the check needs besides the project.
pub struct Instalacion<'a> {
    pub adapters: &'a Path,
    pub gestion: &'a Path,
}

/// Whether one entry is current within a single generation of the set:
/// the new one reads the new path and compares against the new content;
/// the old one reads the old loader path and compares against the old
/// content. The old skill folder name still counts in both generations
/// (that tolerance lives in [`entrada_vigente`]). `leer` supplies the
/// text for a relative path (the filesystem on disk, or a commit).
fn entrada_vigente_en_generacion<F>(rel: &str, contenido: &str, leer: &F, viejo: bool) -> bool
where
    F: Fn(&str) -> Option<String>,
{
    let ruta = if viejo {
        ruta_loader_vieja(rel).unwrap_or_else(|| rel.to_string())
    } else {
        rel.to_string()
    };
    let Some(texto) = leer(&ruta) else {
        return false;
    };
    if is_old_pointer_plugin(rel, &texto) {
        return true;
    }
    let es_proyecto = DEL_PROYECTO.contains(&rel);
    if !viejo {
        return entrada_vigente(Some(&texto), contenido, es_proyecto, PUNTERO);
    }
    // In the old generation a stub that canonically imports the new loader
    // must actually import the old one; merely normalizing to the new
    // content would let a mixed set through with a dangling import.
    let import_viejo = format!("../lib/{LOADER_VIEJO}");
    (!contenido.contains("../lib/relay.js") || texto.contains(&import_viejo))
        && entrada_vigente_loader_viejo(&texto, contenido, es_proyecto, PUNTERO)
}

/// The stale entries of the whole set, empty when it is current. Currency
/// is decided per complete generation, not per entry: first against the
/// new set (new paths, new content); if anything is missing there,
/// against the complete old set (old loader path, stubs importing it).
/// A complete old set counts as current; otherwise the new generation's
/// missing entries are the answer, so a mixed set — new loader with stubs
/// importing the old file, or the reverse — is refused instead of passing
/// entry by entry while its imports dangle.
fn entradas_faltantes<F>(mapa: &BTreeMap<String, String>, leer: &F) -> Vec<String>
where
    F: Fn(&str) -> Option<String>,
{
    let faltan_nuevo: Vec<String> = mapa
        .iter()
        .filter(|(rel, contenido)| !entrada_vigente_en_generacion(rel, contenido, leer, false))
        .map(|(rel, _)| rel.clone())
        .collect();
    if faltan_nuevo.is_empty()
        || mapa
            .iter()
            .all(|(rel, contenido)| entrada_vigente_en_generacion(rel, contenido, leer, true))
    {
        Vec::new()
    } else {
        faltan_nuevo
    }
}

/// `install(project, check=True)`: the stale entries, empty when canonical.
#[must_use]
pub fn errores(project: &Path, i: &Instalacion) -> Vec<String> {
    let mut errores = entradas_faltantes(&entradas(i.adapters), &|ruta: &str| {
        std::fs::read_to_string(project.join(ruta)).ok()
    });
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
/// (`installation.ruta_fuente`). `focus` went native in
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
    format!(
        "la entrada canónica debe estar commiteada en main: {rel}; \
         haz commit de ese archivo y push a main"
    )
}

/// `_validar_base_consumidor`: every canonical entry committed in `main`.
pub fn validar_consumidor(project: &Path, main: &str, adapters: &Path) -> Result<(), String> {
    let mapa = entradas(adapters);
    if let Some(rel) =
        entradas_faltantes(&mapa, &|ruta: &str| en_commit(project, main, ruta)).first()
    {
        return Err(commiteada(rel));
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
    let mapa = entradas(adapters);
    if let Some(rel) =
        entradas_faltantes(&mapa, &|ruta: &str| en_commit(project, base, ruta)).first()
    {
        return Err(commiteada(rel));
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

#[cfg(test)]
mod pruebas {
    use super::commiteada;

    /// COMANDOS-COPIABLES 3: el rechazo por entrada sin commitear dice
    /// que se haga commit de ese archivo y push a main.
    #[test]
    fn rechazo_sin_commitear_dice_hacer_commit_y_push_a_main() {
        let mensaje = commiteada("adapters/implante de prueba.js");
        assert!(
            mensaje.contains("la entrada canónica debe estar commiteada en main"),
            "{mensaje}"
        );
        assert!(
            mensaje.contains("adapters/implante de prueba.js"),
            "debe nombrar el archivo: {mensaje}"
        );
        assert!(
            mensaje.contains("haz commit de ese archivo y push a main"),
            "debe decir el arreglo (commit y push a main): {mensaje}"
        );
    }
}
