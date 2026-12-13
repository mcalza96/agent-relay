//! The installed skill stays fresh (native `skill_al_dia`, PY-CUT-SWEEP-R2).
//!
//! Ports `scripts/sweep/skill_sync.py` whole: the per-command skill gate
//! (`verify`, no network), the check-clock consumer (`synchronize`, fetch
//! plus gate) and the `skill_al_dia` command. Decisions reuse
//! [`relay_dist::skill`] (`decidir`, `destino`, `mds`, `texto`,
//! `binario_viejo`); the publish reuses `firma::atender`; notices go
//! through the native mailbox writer. The `--forzar` checkout advance below
//! stays as it was (CHECKOUT-TRAS-MERGE-MANO). The gate-process snapshot
//! (`instantanea`) had no Python caller left and already lives in
//! `relay_dist::snapshot`, so it is not ported.

#[path = "skill_al_dia/avisos.rs"]
pub mod avisos;
#[path = "skill_al_dia/origen.rs"]
pub mod origen;
#[path = "skill_al_dia/plugin_claude.rs"]
pub mod plugin_claude;
#[path = "skill_al_dia/puerta.rs"]
pub mod puerta;
#[path = "skill_al_dia/rutas.rs"]
pub mod rutas;
#[path = "skill_al_dia/sincronizar.rs"]
pub mod sincronizar;

pub use origen::avanzar_si_forzar;
pub use puerta::verify;
pub use sincronizar::{avanzar_tras_merge, run};
