//! Native writer for the `buzon-relay` Claude plugin settings
//! (BUZON-RELAY-NATIVO).
//!
//! The marketplace entry, `enabledPlugins` and
//! `env.AGENT_RELAY_RELAY = ["<skill>/bin/relay"]` are fused into
//! `<project>/.claude/settings.local.json`, preserving every other key.
//! Those values are absolute paths of this machine, so they go to the
//! per-machine file, which [`ensure`] keeps git-ignored; the shared
//! `.claude/settings.json` is only read, for the argv older installs wrote
//! there. A stored relay argv that points at a file which no longer exists
//! (the deleted `scripts/relay.py`, RUST-94-CORTE-FINAL) is rewritten to
//! the native binary; the startup check in the skill gate says so on
//! stderr when it corrects one. Both `relay install` and `skill_al_dia`
//! write through [`ensure`]; `skill_al_dia` also brings every installed
//! copy of the plugin to the skill's version through the [`PluginCli`]
//! port, and `relay install --check` reads [`estado`] plus [`estado_plugin`].

use std::path::{Path, PathBuf};

use relay_git::arbol::{Git, GitCli};
use serde_json::Value;

use super::origen::checkout_principal;
use super::rutas::skill_dir;

/// Marketplace name both sides agree on (`agent-relay`).
const MARKETPLACE: &str = "agent-relay";

/// `enabledPlugins` key enabling the plugin (`buzon-relay@agent-relay`).
const PLUGIN_KEY: &str = "buzon-relay@agent-relay";

/// Marketplace entry name of the plugin.
const PLUGIN_NAME: &str = "buzon-relay";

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

/// The per-machine file the plugin keys go to, relative to the project.
const LOCAL: &str = ".claude/settings.local.json";

/// `<project>/.claude/settings.local.json`: where the plugin keys are written.
fn settings_path(project: &Path) -> PathBuf {
    project.join(LOCAL)
}

/// `<project>/.claude/settings.json`: the shared file older installs wrote
/// the relay argv to. Read only, to repair a broken argv left there.
fn shared_settings_path(project: &Path) -> PathBuf {
    project.join(".claude/settings.json")
}

/// The native binary the plugin must invoke (`<skill>/bin/relay`).
fn relay_binary(skill: &Path) -> PathBuf {
    skill.join("bin").join("relay")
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

/// One argv token is broken when it names a path (contains a separator) that
/// does not exist. Bare command names resolve through `PATH` and are left
/// alone; a relative path resolves against the project.
fn token_points_at_missing_file(token: &str, project: &Path) -> bool {
    if !token.chars().any(std::path::is_separator) {
        return false;
    }
    let expanded = match token.strip_prefix('~') {
        Some(rest) if rest.starts_with(std::path::is_separator) => {
            let home = relay_core::entorno::casa().unwrap_or_default();
            home.join(&rest[1..])
        }
        _ => PathBuf::from(token),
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
    let corrected = if let Some(root) = next.as_object_mut() {
        let marketplace = root
            .entry("extraKnownMarketplaces")
            .or_insert_with(|| serde_json::json!({}));
        if !marketplace.is_object() {
            *marketplace = serde_json::json!({});
        }
        if let Some(marketplace) = marketplace.as_object_mut() {
            marketplace.insert(
                MARKETPLACE.to_string(),
                serde_json::json!({
                    "source": {"source": "directory", "path": skill.to_string_lossy()},
                }),
            );
        }
        let enabled = root
            .entry("enabledPlugins")
            .or_insert_with(|| serde_json::json!({}));
        if !enabled.is_object() {
            *enabled = serde_json::json!({});
        }
        if let Some(enabled) = enabled.as_object_mut() {
            enabled.insert(PLUGIN_KEY.to_string(), Value::Bool(true));
        }
        let env = root.entry("env").or_insert_with(|| serde_json::json!({}));
        if !env.is_object() {
            *env = serde_json::json!({});
        }
        match env.as_object_mut() {
            Some(env) => match env.get(RELAY_ENV) {
                Some(current) if !relay_points_at_missing_file(current, project) => None,
                current => {
                    let corrected = current.map(describe);
                    env.insert(RELAY_ENV.to_string(), native_value(skill));
                    corrected
                }
            },
            None => None,
        }
    } else {
        None
    };
    let outcome = Outcome {
        changed: next != *settings,
        corrected,
    };
    (next, outcome)
}

/// The skill as one path whatever route reached it: a symlinked install
/// (`~/.agents/skills/x -> ~/.claude/skills/x`) and its target must write
/// the same marketplace path, or each writer would undo the other.
fn canonical(skill: &Path) -> PathBuf {
    relay_core::fs::canonical(skill).unwrap_or_else(|_| skill.to_path_buf())
}

/// The settings at `path`: `{}` when missing, an error when unreadable.
fn read_settings_file(path: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| format!("{}: settings ilegible ({e})", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(serde_json::json!({})),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Keep the per-machine settings file out of git: when the project is a
/// git work tree and git does not ignore it yet, append it to the
/// project's `.gitignore`. Outside a git work tree there is nothing to do.
fn keep_local_ignored(project: &Path) -> Result<(), String> {
    if GitCli
        .correr(project, &["rev-parse", "--is-inside-work-tree"])
        .is_err()
    {
        return Ok(());
    }
    if GitCli
        .correr(project, &["check-ignore", "-q", LOCAL])
        .is_ok()
    {
        return Ok(());
    }
    let path = project.join(".gitignore");
    let mut text = std::fs::read_to_string(&path).unwrap_or_default();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(LOCAL);
    text.push('\n');
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// `~/.claude/plugins/installed_plugins.json`: the single source of the
/// installed plugin state (never a copy in the settings).
pub fn installed_file() -> Option<PathBuf> {
    relay_core::entorno::casa().map(|home| home.join(".claude/plugins/installed_plugins.json"))
}

/// One installed row of the plugin: scope, owning project and version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub scope: String,
    pub project: Option<PathBuf>,
    pub version: String,
}

/// The plugin rows of `installed_plugins.json`; an unreadable file has none.
fn installed_rows(file: &Path) -> Vec<Installed> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    json.get("plugins")
        .and_then(|plugins| plugins.get(PLUGIN_KEY))
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    Some(Installed {
                        scope: row
                            .get("scope")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        project: row
                            .get("projectPath")
                            .and_then(Value::as_str)
                            .map(PathBuf::from),
                        version: row.get("version").and_then(Value::as_str)?.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The plugin version the skill offers, from its marketplace catalog.
fn offered_version(skill: &Path) -> Option<String> {
    let text = std::fs::read_to_string(skill.join(".claude-plugin/marketplace.json")).ok()?;
    let json: Value = serde_json::from_str(&text).ok()?;
    let plugins = json.get("plugins").and_then(Value::as_array)?;
    plugins
        .iter()
        .find(|p| p.get("name").and_then(Value::as_str) == Some(PLUGIN_NAME))
        .or_else(|| plugins.first())
        .and_then(|p| p.get("version"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Numeric sort key of a version (`0.10.0` sorts after `0.3.0`).
fn version_key(version: &str) -> Vec<u64> {
    version
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse().ok())
        .collect()
}

/// Version half of `relay install --check`: every installed row must match
/// the skill's version. `None` when they agree or the skill declares none;
/// else one line naming both.
pub fn estado_plugin(skill: &Path, file: Option<&Path>) -> Option<String> {
    let available = offered_version(skill)?;
    installed_rows(file?)
        .into_iter()
        .find(|row| row.version != available)
        .map(|row| {
            format!(
                "instalado {} y disponible {available} (corre `relay skill_al_dia <buzon>`)",
                row.version
            )
        })
}

/// The harness CLI operation the plugin adapter needs: bring one installed
/// row to the marketplace version. The real port is the claude CLI; tests
/// answer with a double.
pub trait PluginCli {
    fn update(&self, installed: &Installed) -> Result<(), String>;
}

/// The claude CLI as the plugin port: `claude plugin update <plugin>` per
/// row, in the row's project for the project/local scopes.
pub struct ClaudeCli;

impl PluginCli for ClaudeCli {
    fn update(&self, installed: &Installed) -> Result<(), String> {
        let mut cmd = std::process::Command::new(relay_harness::fabrica::binario_claude());
        cmd.args(["plugin", "update", PLUGIN_KEY, "-y", "--json"]);
        if !installed.scope.is_empty() {
            cmd.args(["--scope", &installed.scope]);
        }
        if let Some(project) = &installed.project {
            cmd.current_dir(project);
        }
        let output = cmd.output().map_err(|e| e.to_string())?;
        if output.status.success() {
            return Ok(());
        }
        Err(String::from_utf8_lossy(&output.stderr)
            .lines()
            .next()
            .unwrap_or("plugin update failed")
            .to_string())
    }
}

/// Updates every installed row whose version differs from the skill's,
/// through `cli`; returns the notice when at least one moved.
pub fn sync_installed(skill: &Path, file: &Path, cli: &dyn PluginCli) -> Option<String> {
    let available = offered_version(skill)?;
    let stale: Vec<Installed> = installed_rows(file)
        .into_iter()
        .filter(|row| row.version != available)
        .collect();
    let mut moved: Vec<&Installed> = Vec::new();
    for row in &stale {
        if cli.update(row).is_ok() {
            moved.push(row);
        }
    }
    let desde = moved
        .iter()
        .min_by_key(|row| version_key(&row.version))
        .map(|row| row.version.clone())?;
    Some(format!(
        "plugin actualizado de {desde} a {available}: reinicia o recarga los plugins"
    ))
}

/// What `relay install --check` reports: `None` when the plugin is
/// installed for `project` and points at files that exist, else the first
/// problem in one line. Writes nothing.
pub fn estado(project: &Path, skill: &Path) -> Option<String> {
    let skill = &canonical(skill);
    let manifest = skill.join(".claude-plugin/marketplace.json");
    if !manifest.is_file() {
        return Some(format!(
            "falta {}: la skill no trae el plugin buzon-relay",
            manifest.display()
        ));
    }
    if !relay_binary(skill).is_file() {
        return Some(format!("falta {}", relay_binary(skill).display()));
    }
    let path = settings_path(project);
    let settings = match read_settings_file(&path) {
        Ok(s) => s,
        Err(e) => return Some(e),
    };
    let (_, outcome) = reconciled(&settings, project, skill);
    outcome.changed.then(|| {
        format!(
            "{}: plugin buzon-relay sin instalar o desactualizado (corre `relay install {}`)",
            path.display(),
            project.display()
        )
    })
}

/// Fuse the plugin settings into `<project>/.claude/settings.local.json`
/// (creating the file when missing), keep that file git-ignored, and report
/// what changed. A corrupt settings file is an error, never silently
/// overwritten.
pub fn ensure(project: &Path, skill: &Path) -> Result<Outcome, String> {
    let skill = &canonical(skill);
    let path = settings_path(project);
    let settings = read_settings_file(&path)?;
    let (next, outcome) = reconciled(&settings, project, skill);
    keep_local_ignored(project)?;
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
    // The local file wins when it holds the key; else the shared one, where
    // installs before the per-machine file stored it.
    let stored = |path: PathBuf| -> Option<Value> {
        let text = std::fs::read_to_string(path).ok()?;
        let settings: Value = serde_json::from_str(&text).ok()?;
        settings.get("env")?.get(RELAY_ENV).cloned()
    };
    let path = settings_path(&project);
    let current = stored(path.clone()).or_else(|| stored(shared_settings_path(&project)))?;
    if !relay_points_at_missing_file(&current, &project) {
        return None;
    }
    let previous = describe(&current);
    // A broken argv in the shared file is overridden by the one written
    // to the local file, so the pass counts when it wrote anything.
    let outcome = ensure(&project, Path::new(skill)).ok()?;
    if !outcome.changed {
        return None;
    }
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
    // A pre-rename install left the old skill path in the project's
    // loaders and settings; rewrite those before fusing the plugin keys.
    if let Err(e) = relay_dist::skill::migrar_configs(&project) {
        eprintln!("skill_al_dia: migración de configs ({e})");
    }
    let Ok(skill) = skill_dir() else {
        return;
    };
    let _ = ensure(&project, Path::new(&skill));
}

/// Installer path: bring every installed copy of the plugin to the skill's
/// version. Returns the notice when one moved.
pub(crate) fn update_installed() -> Option<String> {
    let skill = skill_dir().ok()?;
    let file = installed_file()?;
    sync_installed(Path::new(&skill), &file, &ClaudeCli)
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
        // Canonical, as the writer stores it (macOS temp dirs are symlinked).
        relay_core::fs::canonical(&skill).unwrap()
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
                "AGENT_RELAY_RELAY": format!(
                    "[\"python3.14\", {}]",
                    relay_core::testkit::repo::quoted_path(&missing)
                ),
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
        // Compare as a path, never as text: the separator spelling is not
        // part of the path's identity (`bin/relay` vs `bin\relay`).
        let stored = after["env"]["AGENT_RELAY_RELAY"]
            .as_str()
            .expect("stored relay argv");
        let argv: Vec<String> = serde_json::from_str(stored).unwrap();
        assert_eq!(argv.len(), 1, "{stored}");
        assert_eq!(
            Path::new(&argv[0]),
            skill.join("bin").join("relay").as_path()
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
        // Compare as a path, never as text: the separator spelling is not
        // part of the path's identity (`bin/relay` vs `bin\relay`).
        let stored = after["env"]["AGENT_RELAY_RELAY"]
            .as_str()
            .expect("stored relay argv");
        let argv: Vec<String> = serde_json::from_str(stored).unwrap();
        assert_eq!(argv.len(), 1, "{stored}");
        assert_eq!(
            Path::new(&argv[0]),
            skill.join("bin").join("relay").as_path()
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
    fn estado_reports_a_missing_plugin_until_ensure_installs_it() {
        let base = tempfile::tempdir().unwrap();
        let skill = skill_with_binary(base.path());
        let project = base.path().join("proyecto");
        std::fs::create_dir_all(&project).unwrap();
        let sin_manifiesto = estado(&project, &skill).expect("no marketplace yet");
        assert!(
            sin_manifiesto.contains("marketplace.json"),
            "{sin_manifiesto}"
        );
        std::fs::create_dir_all(skill.join(".claude-plugin")).unwrap();
        std::fs::write(skill.join(".claude-plugin/marketplace.json"), "{}").unwrap();
        let falta = estado(&project, &skill).expect("not installed yet");
        assert!(falta.contains("sin instalar"), "{falta}");
        ensure(&project, &skill).unwrap();
        assert_eq!(
            estado(&project, &skill),
            None,
            "installed and pointing at real files"
        );
        assert!(
            !project.join(".gitignore").exists(),
            "outside a git work tree nothing is appended"
        );
    }

    // Symlinks on Windows need a privilege the CI runner does not have.
    #[cfg(unix)]
    #[test]
    fn a_symlinked_skill_and_its_target_write_the_same_paths() {
        let base = tempfile::tempdir().unwrap();
        let skill = skill_with_binary(base.path());
        std::fs::create_dir_all(skill.join(".claude-plugin")).unwrap();
        std::fs::write(skill.join(".claude-plugin/marketplace.json"), "{}").unwrap();
        let link = base.path().join("enlace");
        std::os::unix::fs::symlink(&skill, &link).unwrap();
        let project = base.path().join("proyecto");
        std::fs::create_dir_all(&project).unwrap();
        ensure(&project, &link).unwrap();
        assert_eq!(
            estado(&project, &skill),
            None,
            "the target sees it installed"
        );
        let again = ensure(&project, &skill).unwrap();
        assert!(
            !again.changed,
            "the target does not rewrite what the link wrote"
        );
    }

    #[test]
    fn a_relay_argv_naming_an_existing_file_is_kept() {
        let base = tempfile::tempdir().unwrap();
        let skill = skill_with_binary(base.path());
        let project = base.path().join("proyecto");
        let custom = base.path().join("mi-relay");
        std::fs::write(&custom, "").unwrap();
        let stored = format!("[{}]", relay_core::testkit::repo::quoted_path(&custom));
        write_settings(
            &project,
            &serde_json::json!({"env": {"AGENT_RELAY_RELAY": stored}}),
        );
        let outcome = ensure(&project, &skill).unwrap();
        assert_eq!(outcome.corrected, None, "an existing file is not rewritten");
        assert_eq!(read_settings(&project)["env"]["AGENT_RELAY_RELAY"], stored);
    }

    /// A skill whose marketplace catalog offers `version`.
    fn skill_with_plugin(base: &Path, version: &str) -> PathBuf {
        let skill = skill_with_binary(base);
        std::fs::create_dir_all(skill.join(".claude-plugin")).unwrap();
        std::fs::write(
            skill.join(".claude-plugin/marketplace.json"),
            serde_json::json!({"plugins": [{"name": PLUGIN_NAME, "version": version}]}).to_string(),
        )
        .unwrap();
        skill
    }

    /// `installed_plugins.json` with one row per `(scope, project, version)`.
    fn write_installed(base: &Path, rows: &[(&str, Option<&str>, &str)]) -> PathBuf {
        let path = base.join("installed_plugins.json");
        let rows: Vec<Value> = rows
            .iter()
            .map(|(scope, project, version)| {
                let mut row = serde_json::json!({"scope": scope, "version": version});
                if let Some(project) = project {
                    row["projectPath"] = Value::String((*project).to_string());
                }
                row
            })
            .collect();
        std::fs::write(
            &path,
            serde_json::json!({"version": 2, "plugins": {PLUGIN_KEY: rows}}).to_string(),
        )
        .unwrap();
        path
    }

    #[derive(Default)]
    struct DobleCli(std::cell::RefCell<Vec<Installed>>);

    impl PluginCli for DobleCli {
        fn update(&self, installed: &Installed) -> Result<(), String> {
            self.0.borrow_mut().push(installed.clone());
            Ok(())
        }
    }

    #[test]
    fn an_installed_copy_behind_the_skill_is_updated_and_announced() {
        let base = tempfile::tempdir().unwrap();
        let skill = skill_with_plugin(base.path(), "0.3.2");
        let file = write_installed(base.path(), &[("project", Some("/p"), "0.3.0")]);
        let cli = DobleCli::default();
        assert_eq!(
            sync_installed(&skill, &file, &cli).as_deref(),
            Some("plugin actualizado de 0.3.0 a 0.3.2: reinicia o recarga los plugins")
        );
        assert_eq!(cli.0.borrow().len(), 1, "one CLI call per stale row");
        assert_eq!(cli.0.borrow()[0].scope, "project");
    }

    #[test]
    fn a_matching_copy_invokes_nothing() {
        let base = tempfile::tempdir().unwrap();
        let skill = skill_with_plugin(base.path(), "0.3.2");
        let file = write_installed(base.path(), &[("local", Some("/p"), "0.3.2")]);
        let cli = DobleCli::default();
        assert_eq!(sync_installed(&skill, &file, &cli), None);
        assert!(cli.0.borrow().is_empty(), "no update for a matching row");
    }

    #[test]
    fn every_installed_row_is_updated_and_the_oldest_is_named() {
        let base = tempfile::tempdir().unwrap();
        let skill = skill_with_plugin(base.path(), "0.3.2");
        let file = write_installed(
            base.path(),
            &[
                ("project", Some("/p"), "0.3.0"),
                ("local", Some("/p"), "0.2.0"),
                ("user", None, "0.3.2"),
            ],
        );
        let cli = DobleCli::default();
        assert_eq!(
            sync_installed(&skill, &file, &cli).as_deref(),
            Some("plugin actualizado de 0.2.0 a 0.3.2: reinicia o recarga los plugins")
        );
        assert_eq!(
            cli.0.borrow().len(),
            2,
            "each stale scope, not the fresh one"
        );
    }

    #[test]
    fn check_names_the_installed_and_the_available_version() {
        let base = tempfile::tempdir().unwrap();
        let skill = skill_with_plugin(base.path(), "0.3.2");
        let file = write_installed(base.path(), &[("project", Some("/p"), "0.3.0")]);
        let problema = estado_plugin(&skill, Some(&file)).expect("a stale copy is a problem");
        assert!(
            problema.contains("0.3.0") && problema.contains("0.3.2"),
            "{problema}"
        );
        let file = write_installed(base.path(), &[("project", Some("/p"), "0.3.2")]);
        assert_eq!(estado_plugin(&skill, Some(&file)), None);
    }
}
