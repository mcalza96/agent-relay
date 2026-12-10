use std::path::{Path, PathBuf};

/// Installed skill dir override (`paths.skill_dir`).
const SKILL_ENV: &str = "SCRUM_SKILL";

/// Default installed skill dir.
const SKILL_DEFAULT: &str = ".agents/skills/scrum-kanban-agents";

pub(crate) fn real(ruta: &Path) -> PathBuf {
    std::fs::canonicalize(ruta).unwrap_or_else(|_| ruta.to_path_buf())
}

/// Folder of the installed skill (the one stubs load at runtime).
pub(crate) fn skill_dir() -> Result<String, String> {
    let env = std::env::var(SKILL_ENV).unwrap_or_default();
    if !env.trim().is_empty() {
        return Ok(env);
    }
    let home = std::env::var("HOME").map_err(|_| "sin HOME para la skill instalada".to_string())?;
    Ok(Path::new(&home)
        .join(SKILL_DEFAULT)
        .to_string_lossy()
        .into_owned())
}

/// Gestion of `path`: `SCRUM_GESTION`/`GESTION`, the dev-worktree marker,
/// `.scrum.toml`, else the path itself (`config.raiz_gestion` order).
pub(crate) fn gestion_of(path: &Path) -> PathBuf {
    for name in ["SCRUM_GESTION", "GESTION"] {
        if let Ok(raw) = std::env::var(name) {
            if !raw.trim().is_empty() {
                return PathBuf::from(raw.trim());
            }
        }
    }
    if let Ok(Some(meta)) = relay_request::lineas_sync::metadata(path) {
        if let Some(gestion) = meta.get("gestion").and_then(|g| g.as_str()) {
            if !gestion.is_empty() {
                return PathBuf::from(gestion);
            }
        }
    }
    let real_path = real(path);
    let mut dir = if real_path.is_file() {
        real_path.parent().map(Path::to_path_buf)
    } else {
        Some(real_path.clone())
    };
    while let Some(current) = dir {
        let declared = current.join(".scrum.toml").is_file().then(|| {
            std::fs::read_to_string(current.join(".scrum.toml"))
                .ok()
                .and_then(|t| {
                    t.lines().find_map(|l| {
                        l.split_once('=').and_then(|(k, v)| {
                            (k.trim() == "gestion").then(|| {
                                v.trim().trim_matches(|c| c == '"' || c == '\'').to_string()
                            })
                        })
                    })
                })
        });
        if let Some(Some(gestion)) = declared {
            if !gestion.is_empty() && gestion != "." && gestion != "./" {
                let resolved = Path::new(&gestion);
                return if resolved.is_absolute() {
                    resolved.to_path_buf()
                } else {
                    current.join(resolved)
                };
            }
        }
        dir = current.parent().map(Path::to_path_buf);
    }
    real_path
}

/// Inbox folder of the running project, or `None` when unresolvable.
fn mailbox_root() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    let inbox = gestion_of(&cwd).join("inbox");
    inbox.is_dir().then_some(inbox)
}

pub(crate) fn mailbox_root_str() -> Option<String> {
    mailbox_root().map(|p| p.to_string_lossy().into_owned())
}
