/// Installed skill dir override (`paths.skill_dir`).
const SKILL_ENV: &str = "AGENT_RELAY_SKILL";

/// Default installed skill dir.
const SKILL_DEFAULT: &str = ".agents/skills/scrum-kanban-agents";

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
