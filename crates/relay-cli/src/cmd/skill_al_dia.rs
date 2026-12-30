//! Installed skill stays fresh: per-command gate (`verify`, no network),
//! `synchronize` (fetch plus gate), `skill_al_dia` command. Decisions reuse
//! [`relay_dist::skill`]; publish reuses [`relay_dist::firma::publish`]; `--forzar`
//! checkout advance is best-effort before sync.

#[path = "skill_al_dia/avisos.rs"]
pub mod avisos;
#[path = "skill_al_dia/clone.rs"]
pub mod clone;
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
pub use sincronizar::{run, schedule_detached_advance};
