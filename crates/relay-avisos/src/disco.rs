//! AVISO-DISCO: low disk stops every launch, so the owner hears it.
//!
//! 2026-12-08: free disk sat under the floor for over 20 minutes with 0 devs
//! and only the launcher's tick log knew. The avisos pass measures the disk
//! of the gestion and, under the floor, sends one `[al-dueño]` per day.

use std::path::Path;

/// Default free-disk floor under which no dev is launched (GB).
pub const DISCO_MIN_GB: f64 = 20.0;

/// Free-disk floor of this machine: `[topes] gate_disco_min_gb` of the
/// machine config, else [`DISCO_MIN_GB`]. The launcher and the daily notice
/// read this one value (owner 2026-12-15: 20 → 15 while the disk sits at
/// 17 GB and the rest of the usage is shared APFS clones).
#[must_use]
pub fn minimo() -> f64 {
    minimo_en(relay_core::entorno::agent_relay_dir().as_deref())
}

/// [`minimo`] with the machine dir injected (tests).
#[must_use]
pub fn minimo_en(dir: Option<&Path>) -> f64 {
    dir.and_then(|d| relay_config::tope_maquina_en(d, "gate_disco_min_gb"))
        .filter(|gb| *gb > 0.0)
        .unwrap_or(DISCO_MIN_GB)
}

/// Free GB on the volume of `ruta`; infinite when it cannot be read
/// (fail-open: an unreadable disk never blocks or alarms).
#[must_use]
pub fn libre_gb(ruta: &Path) -> f64 {
    nix::sys::statvfs::statvfs(ruta)
        .ok()
        .map_or(f64::INFINITY, |v| {
            v.blocks_available() as f64 * v.fragment_size() as f64 / 1_000_000_000.0
        })
}

/// `(texto, clave)` of the daily notice when `libre` is under `minimo`;
/// `dia` (YYYY-MM-DD) keys it so the pass sends it once per day.
#[must_use]
pub fn aviso(libre: f64, minimo: f64, dia: &str) -> Option<(String, String)> {
    if libre >= minimo {
        return None;
    }
    let texto = format!(
        "[al-dueño] disco bajo: {libre:.1} GB libres < {minimo:.0} GB, el lanzador no arranca \
         devs. Libera espacio (target/ de worktrees cerrados, cachés de build) para reanudar."
    );
    Some((texto, format!("disco-bajo:{dia}")))
}
