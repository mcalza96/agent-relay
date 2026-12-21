//! The machine quota as the launcher asks it (RUST-91A-LANZADOR L3): ports
//! `records.puede_lanzar` (count here, decide in [`crate::cupo`]). Every
//! registered gestion counts its live devs; a real registry skips the
//! entries whose repo lives in the system temp (the suite's leftovers).

use super::vivos::vivos_en;
use crate::contexto::proyectos_registrados;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The machine cap of this user (`[topes] devs_maquina`, default 12).
#[must_use]
pub fn tope() -> usize {
    crate::cupo::cupo_maquina(relay_core::entorno::agent_relay_dir().as_deref())
}

/// Build-cache cap in bytes from the machine config at `casa`
/// (`[topes] cache_build_max_gb`, the one key; see [`crate::cupo`]).
#[must_use]
pub fn cache_cap_bytes(casa: &Path) -> Option<u64> {
    crate::cupo::cache_build_max_bytes(Some(casa))
}

fn expand_home(valor: &str) -> PathBuf {
    if let Some(resto) = valor.strip_prefix("~/") {
        if let Some(casa) = relay_core::entorno::casa() {
            return casa.join(resto);
        }
    }
    PathBuf::from(valor)
}

fn agrega(out: &mut Vec<crate::recursos::CacheCandidate>, dir: PathBuf, protected: bool) {
    // Protection wins on collision: one owner in use protects the dir
    // even when another listing called it unprotected.
    if let Some(previo) = out.iter_mut().find(|c| c.dir == dir) {
        previo.protected |= protected;
    } else {
        out.push(crate::recursos::CacheCandidate { dir, protected });
    }
}

/// Every build-cache directory the machine cap judges, per registered
/// project `(repo, gestion)`: the shared `[resources.cache]` store of the
/// gate/devs and the declared `build_dirs` of the main checkout and of
/// each managed worktree. A worktree's output is protected while its dev
/// lives (marker session alive) or its owner is unknown (no marker: fail
/// closed); the main checkout's output is protected while any process
/// lives under it. The shared store is regenerable but *in use* while
/// any resource-slot holder is alive or any process carries it as
/// `CARGO_TARGET_DIR` — deleting it mid-build reds the gate with "no
/// results", so in-use means protected like a live dev's `target`.
#[must_use]
pub fn cache_candidates(proyectos: &[(PathBuf, PathBuf)]) -> Vec<crate::recursos::CacheCandidate> {
    let mut out = Vec::new();
    // One slot/env probe per distinct shared dir, shared by projects
    // declaring the same store.
    let mut en_uso: HashMap<PathBuf, bool> = HashMap::new();
    let compartida_en_uso = |dir: &Path, cache: &mut HashMap<PathBuf, bool>| {
        *cache.entry(dir.to_path_buf()).or_insert_with(|| {
            let slot_vivo = relay_core::entorno::agent_relay_dir().is_none_or(|maquina| {
                relay_gate::ranuras::hay_titular(&relay_gate::ranuras::dir_ranuras(&maquina))
            });
            slot_vivo || crate::recursos::proceso_usa_cargo_target_dir(dir)
        })
    };
    for (repo, gestion) in proyectos {
        let Ok(cfg) = relay_config::leer(repo) else {
            continue;
        };
        if let Some(cache) = cfg.resources.as_ref().and_then(|r| r.cache.as_ref()) {
            let dir = expand_home(&cache.dir);
            let protegida = compartida_en_uso(&dir, &mut en_uso);
            agrega(&mut out, dir, protegida);
        }
        let build_dirs = crate::recursos::build_dirs(&cfg);
        if build_dirs.is_empty() {
            continue;
        }
        let en_vivo = !crate::recursos::live_pids_under(repo).is_empty();
        for bd in &build_dirs {
            agrega(&mut out, repo.join(bd), en_vivo);
        }
        let raiz = relay_core::fs::worktrees_root(repo);
        let Ok(rd) = std::fs::read_dir(&raiz) else {
            continue;
        };
        let mut wts: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        wts.sort();
        for wt in wts {
            let marker = crate::delivery::marker(&wt).ok().flatten();
            let protegido = match &marker {
                Some(m) => {
                    let puerto = crate::recursos::puerto_real(&gestion.join("inbox"));
                    !matches!(
                        crate::reacciones::viveza_de(
                            m,
                            Some(&puerto),
                            relay_core::proceso::viva,
                            relay_core::proceso::sigue
                        ),
                        crate::reacciones::Viveza::Muerta
                    )
                }
                None => true,
            };
            for bd in &build_dirs {
                agrega(&mut out, wt.join(bd), protegido);
            }
        }
    }
    out
}

fn real(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

fn temporal(ruta: &str) -> bool {
    let r = real(Path::new(ruta));
    relay_core::fs::temp_roots()
        .iter()
        .map(|t| real(t))
        .any(|t| r.starts_with(t))
}

/// `(repo, gestion)` pairs registered on this machine: real, existing,
/// deduplicated by gestion. The gate/dev retire of the disk relief walks
/// these; [`gestiones`] is the gestion-only view the quota counts.
#[must_use]
pub fn proyectos() -> Vec<(PathBuf, PathBuf)> {
    let casa = relay_core::entorno::agent_relay_dir();
    let registro_real = relay_core::entorno::casa()
        .is_some_and(|h| casa.as_deref().map(real) == Some(real(&h.join(".agent-relay"))));
    let mut vistas: Vec<(PathBuf, PathBuf)> = proyectos_registrados(casa.as_deref())
        .into_iter()
        .filter(|(repo, g)| Path::new(g).is_dir() && !(registro_real && temporal(repo)))
        .map(|(repo, g)| (real(Path::new(&repo)), real(Path::new(&g))))
        .collect();
    vistas.sort();
    vistas.dedup();
    vistas
}

/// `projects.gestiones`: real, existing, deduplicated.
#[must_use]
pub fn gestiones() -> Vec<PathBuf> {
    let casa = relay_core::entorno::agent_relay_dir();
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

/// `(puede, motivo)` for launching one more session from `gestion`, whose
/// own live count is `vivos_local`, with the machine's resources probed by
/// the caller (`cupo::sondear`): the quota rule never reads the real disk, so
/// a test of it cannot go red when the machine runs low (2026-12-09: 10 gate
/// reds on `cupo_lanzador_demanda` while the disk sat under 20 GB). This is
/// the machine itself (cap over devs and reviewers); the fair share of each
/// lane is asked per candidate ([`reparto_dev`]).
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
    let total: usize = todas
        .iter()
        .map(|g| {
            if *g == yo {
                vivos_local
            } else {
                vivos_en(&g.join("inbox"), corriendo).len()
            }
        })
        .sum();
    crate::cupo::admite(tope(), total, recursos, relay_avisos::disco::minimo())
}

/// The dev fair share of `yo` with reviewers set aside: they hold machine
/// slots (`total` counts every live handle) but never the dev share.
/// `vivos` answers one gestion's live handles from its inbox; each count
/// keeps only the devs. `demanda` tells which projects wait for a slot.
/// The one rule: the launcher and the launchable projection both call it.
pub fn reparto_dev(
    tope: usize,
    gestiones: &[PathBuf],
    yo: &Path,
    vivos: &dyn Fn(&Path) -> Vec<Value>,
    demanda: &dyn Fn(&str) -> bool,
) -> (bool, Option<String>) {
    let yo = real(yo);
    let mut todas = gestiones.to_vec();
    todas.sort();
    todas.dedup();
    if !todas.contains(&yo) {
        todas = vec![yo.clone()];
    }
    let clave = |p: &Path| p.to_string_lossy().to_string();
    let mut total = 0;
    let mut conteo: HashMap<String, usize> = HashMap::new();
    for g in &todas {
        let vivos = vivos(g);
        total += vivos.len();
        let devs = vivos
            .iter()
            .filter(|e| !crate::revisores::es_revision(e))
            .count();
        conteo.insert(clave(g), devs);
    }
    crate::cupo::reparto(tope, total, &conteo, &clave(&yo), demanda)
}

/// Reviewer sessions this project may run at once outside the dev fair
/// share: `[revisores] cupo` (one round's lenses when absent).
#[must_use]
pub fn cupo_revisores(project: &Path) -> usize {
    relay_config::proyecto::leer(project)
        .ok()
        .and_then(|c| c.revisores)
        .map_or(1, |r| r.cupo())
}

/// Demand of another gestion as the quota reads it: the memoized launchable
/// rows, computed when stale (#1369). `|_| true` read every idle project as
/// waiting and held each one at its fair share.
pub(crate) fn demanda() -> impl Fn(&str) -> bool {
    let casa = relay_core::entorno::agent_relay_dir();
    let memo = std::env::temp_dir().join("agent-relay-demanda-memo");
    let turno = crate::contexto::turno_actual(casa.as_deref());
    let ahora = relay_core::entorno::Reloj::ahora(&relay_core::entorno::Sistema);
    let ahora_epoch = relay_core::tiempo::parsear_iso(ahora.as_str());
    let ahora_min = crate::lanzables::minutos_de_instante(ahora.as_str());
    move |otra: &str| {
        crate::proyeccion::cupo::demanda_de_otra(
            casa.as_deref(),
            ahora_min,
            &memo,
            otra,
            turno,
            ahora_epoch,
        )
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{cupo_revisores, reparto_dev};
    use std::path::Path;

    #[test]
    fn the_review_lane_defaults_to_one_round() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
        let escribir = |texto: &str| {
            std::fs::write(p.join(".agent-relay/proyecto.toml"), texto).unwrap();
        };
        assert_eq!(cupo_revisores(p), 1, "sin [revisores]");
        escribir("[revisores]\nn = 2\nlentes = [\"a\", \"b\"]\n");
        assert_eq!(cupo_revisores(p), 2, "las lentes de una ronda");
        escribir("[revisores]\nn = 2\nlentes = [\"a\", \"b\"]\nlentes_zona = [\"c\"]\n");
        assert_eq!(cupo_revisores(p), 3, "una ronda con la lente de zona");
        escribir("[revisores]\nn = 2\nlentes = [\"a\", \"b\"]\ncupo = 5\n");
        assert_eq!(cupo_revisores(p), 5, "el cupo declarado manda");
    }

    // REVISION-ANTES-DE-FIRMA (addendum): a reviewer holds a machine slot
    // but never the dev fair share. The projection and the launcher read
    // this one rule instead of each counting for itself.
    #[test]
    fn reviewers_hold_machine_slots_but_not_the_dev_share() {
        let gestiones = vec![
            std::path::PathBuf::from("/a-gestion"),
            std::path::PathBuf::from("/b-gestion"),
        ];
        let vivos = |g: &Path| -> Vec<serde_json::Value> {
            let revisor = serde_json::json!({"id": "REV-T-1--abcdef--inverso", "rol": "revisor"});
            if g == Path::new("/a-gestion") {
                vec![revisor.clone(), revisor]
            } else {
                vec![serde_json::json!({"id": "B--PM-x--1"})]
            }
        };
        let demanda = |g: &str| g == "/b-gestion";
        // a has two reviewers and no dev: its dev share is free, so it
        // launches even while b waits.
        let (puede, razon) = reparto_dev(4, &gestiones, Path::new("/a-gestion"), &vivos, &demanda);
        assert!(puede, "{razon:?}");
        // The same reviewers still count against the machine cap.
        let (puede, razon) = reparto_dev(3, &gestiones, Path::new("/a-gestion"), &vivos, &demanda);
        assert!(!puede);
        assert!(razon.unwrap_or_default().contains("sin cupo"));
    }
}
