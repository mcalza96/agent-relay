//! The machine quota as the launcher asks it (RUST-91A-LANZADOR L3): ports
//! `records.puede_lanzar` (count here, decide in [`crate::cupo`]). Every
//! registered gestion counts its live devs; a real registry skips the
//! entries whose repo lives in the system temp (the suite's leftovers).

use super::vivos::vivos_en;
use crate::contexto::proyectos_registrados;
use crate::cupo::{puede_lanzar, sondear, DISCO_MIN_GB_DEFAULT};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// `umbrales.cupo_maquina`: one cap for the whole machine.
pub const CUPO_MAQUINA: usize = 12;

fn real(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

fn temporal(ruta: &str) -> bool {
    let r = real(Path::new(ruta));
    [std::env::temp_dir(), PathBuf::from("/tmp")]
        .iter()
        .map(|t| real(t))
        .any(|t| r.starts_with(t))
}

/// The registry home: `AGENT_RELAY_DIR` or `~/.agent-relay`.
fn casa() -> Option<PathBuf> {
    std::env::var("AGENT_RELAY_DIR")
        .ok()
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|h| PathBuf::from(h).join(".agent-relay"))
        })
}

/// `projects.gestiones`: real, existing, deduplicated.
#[must_use]
pub fn gestiones() -> Vec<PathBuf> {
    let casa = casa();
    let registro_real = std::env::var("HOME").ok().is_some_and(|h| {
        casa.as_deref().map(real) == Some(real(&Path::new(&h).join(".agent-relay")))
    });
    let mut vistas: Vec<PathBuf> = proyectos_registrados(casa.as_deref())
        .into_iter()
        .filter(|(_, g)| Path::new(g).is_dir())
        .filter(|(repo, _)| !(registro_real && temporal(repo)))
        .map(|(_, g)| real(Path::new(&g)))
        .collect();
    vistas.sort();
    vistas.dedup();
    vistas
}

/// `(puede, motivo)` for launching one more dev from `gestion`, whose own
/// live count is `vivos_local`.
pub fn puede(
    gestion: &Path,
    vivos_local: usize,
    corriendo: &dyn Fn(&Value) -> Option<bool>,
) -> (bool, Option<String>) {
    let yo = real(gestion);
    let mut todas = gestiones();
    if !todas.contains(&yo) {
        todas = vec![yo.clone()];
    }
    let clave = |p: &Path| p.to_string_lossy().to_string();
    let conteo: HashMap<String, usize> = todas
        .iter()
        .map(|g| {
            let n = if *g == yo {
                vivos_local
            } else {
                vivos_en(&g.join("inbox"), corriendo).len()
            };
            (clave(g), n)
        })
        .collect();
    let yo_s = clave(&yo);
    puede_lanzar(
        CUPO_MAQUINA,
        &conteo,
        &yo_s,
        &|_| true,
        &sondear(&yo),
        DISCO_MIN_GB_DEFAULT,
    )
}
