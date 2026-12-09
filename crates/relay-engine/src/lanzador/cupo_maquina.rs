//! The machine quota as the launcher asks it (RUST-91A-LANZADOR L3): ports
//! `records.puede_lanzar` (count here, decide in [`crate::cupo`]). Every
//! registered gestion counts its live devs; a real registry skips the
//! entries whose repo lives in the system temp (the suite's leftovers).

use super::vivos::vivos_en;
use crate::contexto::proyectos_registrados;
use crate::cupo::{puede_lanzar, DISCO_MIN_GB_DEFAULT};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The machine cap of this user (`[topes] devs_maquina`, default 12).
#[must_use]
pub fn tope() -> usize {
    crate::cupo::cupo_maquina(casa().as_deref())
}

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
        .or_else(|| relay_core::entorno::casa().map(|h| h.join(".agent-relay")))
}

/// `projects.gestiones`: real, existing, deduplicated.
#[must_use]
pub fn gestiones() -> Vec<PathBuf> {
    let casa = casa();
    let registro_real = relay_core::entorno::casa()
        .is_some_and(|h| casa.as_deref().map(real) == Some(real(&h.join(".agent-relay"))));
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
/// live count is `vivos_local`, with the machine's resources probed by the
/// caller (`cupo::sondear`): the quota rule never reads the real disk, so a
/// test of it cannot go red when the machine runs low (2026-12-09: 10 gate
/// reds on `cupo_lanzador_demanda` while the disk sat under 20 GB).
pub fn puede(
    gestion: &Path,
    vivos_local: usize,
    corriendo: &dyn Fn(&Value) -> Option<bool>,
    recursos: &crate::cupo::Recursos,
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
    // Another gestion waits only when it has something launchable: the
    // memoized demand, computed when stale (#1369). `|_| true` read every
    // idle project as waiting and held each one at its fair share.
    let casa = casa();
    let memo = std::env::temp_dir().join("agent-relay-demanda-memo");
    let turno = crate::contexto::turno_actual(casa.as_deref());
    let ahora = relay_core::entorno::Reloj::ahora(&relay_core::entorno::Sistema);
    let ahora_epoch = crate::despertar_cuota::parsear_iso(ahora.as_str());
    let ahora_min = crate::lanzables::minutos_de_instante(ahora.as_str());
    let espera = |otra: &str| {
        crate::proyeccion::cupo::demanda_de_otra(
            casa.as_deref(),
            ahora_min,
            &memo,
            otra,
            turno,
            ahora_epoch,
        )
    };
    puede_lanzar(
        tope(),
        &conteo,
        &yo_s,
        &espera,
        recursos,
        DISCO_MIN_GB_DEFAULT,
    )
}
