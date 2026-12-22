/// Installed skill dir override (`paths.skill_dir`).
const SKILL_ENV: &str = "AGENT_RELAY_SKILL";

/// Default installed skill dir, relative to the home dir.
const SKILL_DEFAULT: &str = relay_dist::skill::SKILL_DIR_REL;

/// Folder of the installed skill (the one stubs load at runtime).
pub(crate) fn skill_dir() -> Result<String, String> {
    let env = std::env::var(SKILL_ENV).unwrap_or_default();
    if !env.trim().is_empty() {
        return Ok(env);
    }
    let home = relay_core::entorno::casa()
        .ok_or_else(|| "sin HOME para la skill instalada".to_string())?;
    Ok(home.join(SKILL_DEFAULT).to_string_lossy().into_owned())
}

/// Moves a pre-rename installed skill (`scrum-kanban-agents`) to
/// `agent-relay` under the home dir, once. Best-effort: an explicit
/// `AGENT_RELAY_SKILL` override is never moved, and under the test
/// suite the home it would touch may be the real one. A second run
/// finds nothing to move.
pub(crate) fn migrar_si_hace_falta() {
    if !std::env::var(SKILL_ENV)
        .unwrap_or_default()
        .trim()
        .is_empty()
    {
        return;
    }
    if relay_core::entorno::en_suite() {
        return;
    }
    let Some(casa) = relay_core::entorno::casa() else {
        return;
    };
    match relay_dist::skill::migrar_instalacion(&casa) {
        Ok(movidas) => {
            for nueva in movidas {
                eprintln!("skill_al_dia: migrada a {}", nueva.display());
            }
        }
        Err(e) => eprintln!("skill_al_dia: migración de la skill ({e})"),
    }
}
