//! AVISO-DISCO: low disk stops every launch, so the owner hears it.
//!
//! 2026-12-08: free disk sat under the floor for over 20 minutes with 0 devs
//! and only the launcher's tick log knew. The avisos pass measures the disk
//! of the gestion and, under the floor, sends one `[al-dueño]` per day.

use std::path::Path;

/// Free-disk floor under which no dev is launched (GB).
pub const DISCO_MIN_GB: f64 = 20.0;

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
