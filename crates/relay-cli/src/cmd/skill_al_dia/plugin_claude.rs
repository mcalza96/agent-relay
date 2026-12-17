//! Native writer for the `buzon-relay` Claude plugin settings
//! (BUZON-RELAY-NATIVO).
//!
//! Replaces the old Python `relay install` merge: the marketplace entry,
//! `enabledPlugins` and `env.AGENT_RELAY_RELAY = ["<skill>/bin/relay"]` are
//! fused into `<project>/.claude/settings.json`, preserving every other
//! key. A stored relay argv that points at a file which no longer exists
//! (the deleted `scripts/relay.py`, RUST-94-CORTE-FINAL) is rewritten to
//! the native binary; the startup check in the skill gate says so on
//! stderr when it corrects one.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::origen::checkout_principal;
use super::rutas::skill_dir;

/// Marketplace name both sides agree on (`agent-relay`).
const MARKETPLACE: &str = "agent-relay";

/// `enabledPlugins` key enabling the plugin (`buzon-relay@agent-relay`).
const PLUGIN_KEY: &str = "buzon-relay@agent-relay";

/// Environment variable carrying the relay argv for the plugin.
const RELAY_ENV: &str = "AGENT_RELAY_RELAY";

/// What one [`ensure`] pass did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// The settings file was (re)written.
    pub changed: bool,
    /// Previous relay value when it pointed at a missing file and was
    /// rewritten to the native binary.
    pub corrected: Option<String>,
}

/// `<project>/.claude/settings.json`.
fn settings_path(project: &Path) -> PathBuf {
    project.join(".claude/settings.json")
}

/// The native binary the plugin must invoke (`<skill>/bin/relay`).
fn relay_binary(skill: &Path) -> PathBuf {
    skill.join("bin/relay")
}

/// Tokens of a stored relay value: a JSON-array string (what the writer
/// stores and the plugin parses), a JSON array, or a bare path string.
fn relay_tokens(value: &Value) -> Vec<String> {
    match value {
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(Value::Array(a)) => a
                .iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect(),
            _ => vec![s.clone()],
        },
        Value::Array(a) => a
            .iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

/// One argv token is broken when it names a path (contains `/`) that does
/// not exist. Bare command names resolve through `PATH` and are left
/// alone; a relative path resolves against the project.
fn token_points_at_missing_file(token: &str, project: &Path) -> bool {
    if !token.contains('/') {
        return false;
    }
    let expanded = match token.strip_prefix("~/") {
        Some(rest) => {
            let home = relay_core::entorno::casa().unwrap_or_default();
            home.join(rest)
        }
        None => PathBuf::from(token),
    };
    let candidate = if expanded.is_absolute() {
        expanded
    } else {
        project.join(expanded)
    };
    !candidate.exists()
}

/// True when the stored relay argv names a file that no longer exists.
fn relay_points_at_missing_file(value: &Value, project: &Path) -> bool {
    let tokens = relay_tokens(value);
    !tokens.is_empty()
        && tokens
            .iter()
            .any(|t| token_points_at_missing_file(t, project))
}

/// Human-readable form of a stored relay value, for the correction notice.
fn describe(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The native relay value as stored in `env`: a JSON-array string holding
/// the single binary path (the shape the plugin parses).
fn native_value(skill: &Path) -> Value {
    let argv = vec![relay_binary(skill).to_string_lossy().into_owned()];
    Value::String(serde_json::to_string(&argv).unwrap_or_default())
}

/// Merge the plugin keys into `settings` in memory: the marketplace
/// directory (the installed skill), the enabled plugin, and the native
/// relay argv when the key is missing or points at a missing file. Every
/// other key and sibling entry is preserved.
fn reconciled(settings: &Value, project: &Path, skill: &Path) -> (Value, Outcome) {
    let mut next = settings.clone();
    if !next.is_object() {
        next = serde_json::json!({});
    }
    let corrected = {
        let root = next.as_object_mut().expect("object just ensured");
        let marketplace = root
            .entry("extraKnownMarketplaces")
            .or_insert_with(|| serde_json::json!({}));
        if !marketplace.is_object() {
            *marketplace = serde_json::json!({});
        }
        marketplace
            .as_object_mut()
            .expect("object just ensured")
            .insert(
                MARKETPLACE.to_string(),
                serde_json::json!({
                    "source": {"source": "directory", "path": skill.to_string_lossy()},
                }),
            );
        let enabled = root
            .entry("enabledPlugins")
            .or_insert_with(|| serde_json::json!({}));
        if !enabled.is_object() {
            *enabled = serde_json::json!({});
        }
        enabled
            .as_object_mut()
            .expect("object just ensured")
            .insert(PLUGIN_KEY.to_string(), Value::Bool(true));
        let env = root.entry("env").or_insert_with(|| serde_json::json!({}));
        if !env.is_object() {
            *env = serde_json::json!({});
        }
        let env = env.as_object_mut().expect("object just ensured");
        match env.get(RELAY_ENV) {
            Some(current) if !relay_points_at_missing_file(current, project) => None,
            current => {
                let corrected = current.map(describe);
                env.insert(RELAY_ENV.to_string(), native_value(skill));
                corrected
            }
        }
    };
    let outcome = Outcome {
        changed: next != *settings,
        corrected,
    };
    (next, outcome)
}

/// Fuse the plugin settings into `<project>/.claude/settings.json`
/// (creating the file when missing) and report what changed. A corrupt
/// settings file is an error, never silently overwritten.
pub fn ensure(project: &Path, skill: &Path) -> Result<Outcome, String> {
    let path = settings_path(project);
    let settings: Value = match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| format!("{}: settings ilegible ({e})", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let (next, outcome) = reconciled(&settings, project, skill);
    if outcome.changed {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let text =
            serde_json::to_string_pretty(&next).map_err(|e| format!("{}: {e}", path.display()))?;
        std::fs::write(&path, format!("{text}\n"))
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(outcome)
}

/// Registered project owning `buzon` (or the cwd gestion when `None`),
/// through the projects registry — the same resolution the `--forzar`
/// checkout advance uses.
fn project_of(mailbox: Option<&str>) -> Option<PathBuf> {
    let registro = relay_config::leer_registro(
        &relay_core::entorno::agent_relay_dir()
            .unwrap_or_else(|| PathBuf::from(".agent-relay"))
            .join("proyectos.toml"),
    )
    .ok()?;
    let buzon = match mailbox {
        Some(m) => PathBuf::from(m),
        None => relay_config::inbox_de(&std::env::current_dir().ok()?),
    };
    checkout_principal(&buzon, &registro)
}

/// Startup check (BUZON-RELAY-NATIVO step 2): when the project's stored
/// relay argv names a file that no longer exists, fuse the native settings
/// (step 1) and return the one-line notice for the output. Best-effort:
/// any failure (no registry entry, unreadable settings) is silence, so the
/// skill gate never breaks on this repair.
pub(crate) fn repair_broken(skill: &str, mailbox: Option<&str>) -> Option<String> {
    let project = project_of(mailbox)?;
    let path = settings_path(&project);
    let text = std::fs::read_to_string(&path).ok()?;
    let settings: Value = serde_json::from_str(&text).ok()?;
    let current = settings.get("env")?.get(RELAY_ENV)?;
    if !relay_points_at_missing_file(current, &project) {
        return None;
    }
    let previous = describe(current);
    let outcome = ensure(&project, Path::new(skill)).ok()?;
    outcome.corrected?;
    Some(format!(
        "corrected {RELAY_ENV} in {}: {previous} -> {}",
        path.display(),
        describe(&native_value(Path::new(skill)))
    ))
}

/// Installer path (`skill_al_dia` command): fuse the plugin settings into
/// the project owning `mailbox`. Best-effort and silent.
pub(crate) fn install_for_mailbox(mailbox: &str) {
    let Some(project) = project_of(Some(mailbox)) else {
        return;
    };
    let Ok(skill) = skill_dir() else {
        return;
    };
    let _ = ensure(&project, Path::new(&skill));
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::expect_used)]
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn skill_with_binary(base: &Path) -> PathBuf {
        let skill = base.join("skill");
        std::fs::create_dir_all(skill.join("bin")).unwrap();
        std::fs::write(skill.join("bin/relay"), "").unwrap();
        skill
    }

    fn write_settings(project: &Path, value: &Value) -> PathBuf {
        let path = settings_path(project);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(value).unwrap()).unwrap();
        path
    }

    fn read_settings(project: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(settings_path(project)).unwrap()).unwrap()
    }

    #[test]
    fn a_python_argv_pointing_at_a_missing_file_is_rewritten() {
        let base = tempfile::tempdir().unwrap();
        let skill = skill_with_binary(base.path());
        let project = base.path().join("proyecto");
        let missing = base.path().join("agent-relay/scripts/falta.py");
        let before = serde_json::json!({
            "env": {
                "AGENT_RELAY_RELAY": format!("[\"python3.14\", \"{}\"]", missing.display()),
                "OTRA": "1",
            },
            "hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": "algo"}]}]},
            "enabledPlugins": {"otro@market": true},
        });
        write_settings(&project, &before);
        let outcome = ensure(&project, &skill).unwrap();
        assert!(outcome.changed);
        assert!(outcome.corrected.is_some(), "the correction is reported");
        let after = read_settings(&project);
        assert_eq!(
            after["env"]["AGENT_RELAY_RELAY"],
            Value::String(format!(
                "[\"{}\"]",
                skill.join("bin").join("relay").display()
            ))
        );
        assert_eq!(after["env"]["OTRA"], "1", "sibling env keys survive");
        assert_eq!(after["hooks"], before["hooks"], "unrelated keys survive");
        assert_eq!(after["enabledPlugins"]["otro@market"], true);
        assert_eq!(after["enabledPlugins"][PLUGIN_KEY], true);
        assert_eq!(
            after["extraKnownMarketplaces"][MARKETPLACE]["source"],
            serde_json::json!({"source": "directory", "path": skill.to_string_lossy()}),
        );
        // Idempotent: a second pass changes nothing and corrects nothing.
        let second = ensure(&project, &skill).unwrap();
        assert_eq!(
            second,
            Outcome {
                changed: false,
                corrected: None
            }
        );
    }

    #[test]
    fn a_missing_relay_key_is_added_and_other_keys_survive() {
        let base = tempfile::tempdir().unwrap();
        let skill = skill_with_binary(base.path());
        let project = base.path().join("proyecto");
        let before = serde_json::json!({"hooks": {"SessionStart": []}, "env": {"OTRA": "1"}});
        write_settings(&project, &before);
        let outcome = ensure(&project, &skill).unwrap();
        assert!(outcome.changed);
        assert_eq!(outcome.corrected, None, "nothing pointed at a missing file");
        let after = read_settings(&project);
        assert_eq!(
            after["env"]["AGENT_RELAY_RELAY"],
            Value::String(format!(
                "[\"{}\"]",
                skill.join("bin").join("relay").display()
            ))
        );
        assert_eq!(after["env"]["OTRA"], "1");
        assert_eq!(after["hooks"], before["hooks"]);
    }

    #[test]
    fn a_missing_settings_file_is_created_with_the_plugin_keys() {
        let base = tempfile::tempdir().unwrap();
        let skill = skill_with_binary(base.path());
        let project = base.path().join("proyecto");
        std::fs::create_dir_all(&project).unwrap();
        let outcome = ensure(&project, &skill).unwrap();
        assert!(outcome.changed);
        let after = read_settings(&project);
        assert_eq!(after["enabledPlugins"][PLUGIN_KEY], true);
        assert!(after["env"]["AGENT_RELAY_RELAY"].is_string());
    }

    #[test]
    fn a_relay_argv_naming_an_existing_file_is_kept() {
        let base = tempfile::tempdir().unwrap();
        let skill = skill_with_binary(base.path());
        let project = base.path().join("proyecto");
        let custom = base.path().join("mi-relay");
        std::fs::write(&custom, "").unwrap();
        let stored = format!("[\"{}\"]", custom.display());
        write_settings(
            &project,
            &serde_json::json!({"env": {"AGENT_RELAY_RELAY": stored}}),
        );
        let outcome = ensure(&project, &skill).unwrap();
        assert_eq!(outcome.corrected, None, "an existing file is not rewritten");
        assert_eq!(read_settings(&project)["env"]["AGENT_RELAY_RELAY"], stored);
    }
}
