//! Native writer for the `buzon-relay` Claude plugin settings
//! (BUZON-RELAY-NATIVO).
//!
//! The marketplace entry, `enabledPlugins`, the `SessionStart` hook that
//! runs `<skill>/bin/relay ancla` (no-console `command`/`args` form) after
//! every compaction, and `env.AGENT_RELAY_RELAY = ["<skill>/bin/relay"]` are fused into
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
    relay_core::fs::ruta_programa_instalado(skill)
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

/// The SessionStart ancla hook in Claude Code's no-console form:
/// `"command": "<ruta del binario>"` plus
/// `"args": ["ancla", "${CLAUDE_PROJECT_DIR}"]`. A single quoted shell
/// line loses its backslashes on Windows (the hook runs in Git Bash, so
/// `C:\x\relay` arrives as `C:xrelay`); separate `command`/`args` invoke
/// the binary directly. Its group carries no `matcher`, so it also fires
/// after compaction.
fn hook_ancla(skill: &Path) -> Value {
    serde_json::json!({
        "type": "command",
        "command": relay_binary(skill).to_string_lossy(),
        "args": ["ancla", "${CLAUDE_PROJECT_DIR}"],
    })
}

/// The binary token of a `… ancla …` hook command, when the command is one.
fn binario_de_comando_ancla(command: &str) -> Option<String> {
    let texto = command.trim();
    let (binario, resto) = if let Some(sin_comillas) = texto.strip_prefix('"') {
        let fin = sin_comillas.find('"')?;
        (&sin_comillas[..fin], sin_comillas[fin + 1..].trim_start())
    } else {
        let mut partes = texto.splitn(2, char::is_whitespace);
        let binario = partes.next()?;
        (binario, partes.next().unwrap_or("").trim_start())
    };
    if resto == "ancla" || resto.starts_with("ancla ") || resto.starts_with("ancla\t") {
        Some(binario.to_string())
    } else {
        None
    }
}

/// The binary of an ancla hook object, in either stored form: the
/// no-console form (`command` is the bare binary and `args` starts with
/// `ancla`) or the legacy one-line form parsed by
/// [`binario_de_comando_ancla`]. Both are recognized so an install written
/// by an older `relay` is healthy instead of duplicated.
fn binario_de_hook_ancla(hook: &Value) -> Option<String> {
    let command = hook.get("command")?.as_str()?;
    let args = hook.get("args").and_then(Value::as_array);
    if let Some(args) = args.filter(|a| !a.is_empty()) {
        return match args.first().and_then(Value::as_str) {
            Some("ancla") => {
                let binario = command.trim();
                let binario = binario
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .unwrap_or(binario);
                Some(binario.to_string())
            }
            _ => None,
        };
    }
    binario_de_comando_ancla(command)
}

/// Whether a SessionStart group's `matcher` also fires after compaction:
/// no matcher (or an empty one) fires for every source; otherwise the
/// matcher must name `compact`. A `startup`-only matcher never re-anchors
/// after compacting, so a hook under it alone does not count as healthy.
fn matcher_dispara_al_compactar(matcher: Option<&Value>) -> bool {
    match matcher {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => matcher_texto_dispara_al_compactar(s),
        Some(Value::Array(a)) => {
            a.is_empty()
                || a.iter()
                    .any(|m| m.as_str().is_some_and(matcher_texto_dispara_al_compactar))
        }
        Some(_) => false,
    }
}

fn matcher_texto_dispara_al_compactar(matcher: &str) -> bool {
    let matcher = matcher.trim();
    matcher.is_empty()
        || matcher == ".*"
        || matcher == ".+"
        || matcher
            .split(['|', ','])
            .any(|parte| parte.trim().eq_ignore_ascii_case("compact"))
}

/// The `matcher` of a group as text, for the `--check` message.
fn descripcion_matcher(matcher: Option<&Value>) -> String {
    match matcher {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("|"),
        Some(otro) => otro.to_string(),
    }
}

/// One ancla hook found in a SessionStart group: its binary, whether the
/// group matcher fires after compaction, and whether the binary is gone.
#[derive(Debug, Clone)]
struct EntradaAncla {
    binario: String,
    compacta: bool,
    roto: bool,
    matcher: String,
}

fn entradas_en_grupos(grupos: &[Value], project: &Path) -> Vec<EntradaAncla> {
    let mut entradas = Vec::new();
    for grupo in grupos {
        let matcher = grupo.get("matcher");
        let compacta = matcher_dispara_al_compactar(matcher);
        let descripcion = descripcion_matcher(matcher);
        let Some(hooks) = grupo.get("hooks").and_then(Value::as_array) else {
            continue;
        };
        for hook in hooks {
            if let Some(binario) = binario_de_hook_ancla(hook) {
                let roto = token_points_at_missing_file(&binario, project);
                entradas.push(EntradaAncla {
                    binario,
                    compacta,
                    roto,
                    matcher: descripcion.clone(),
                });
            }
        }
    }
    entradas
}

fn entradas_ancla(settings: &Value, project: &Path) -> Vec<EntradaAncla> {
    let grupos = settings
        .get("hooks")
        .and_then(|hooks| hooks.get("SessionStart"))
        .and_then(Value::as_array);
    grupos
        .map(|g| entradas_en_grupos(g, project))
        .unwrap_or_default()
}

/// What the `SessionStart` ancla hook looks like in one settings value.
#[derive(Debug, Clone, PartialEq, Eq)]
enum HookAncla {
    /// An ancla hook runs, its binary exists, and it also fires after
    /// compaction (no `matcher`, or one that includes `compact`).
    Bien,
    /// No ancla hook at all.
    Falta,
    /// The first ancla hook whose binary does not exist.
    Roto(String),
    /// Every ancla hook sits under a matcher that never fires after
    /// compaction; the payload is that matcher.
    SinCompactar(String),
}

fn estado_hook_ancla(settings: &Value, project: &Path) -> HookAncla {
    let entradas = entradas_ancla(settings, project);
    if entradas.is_empty() {
        return HookAncla::Falta;
    }
    if let Some(roto) = entradas.iter().find(|e| e.roto) {
        return HookAncla::Roto(roto.binario.clone());
    }
    match entradas.iter().find(|e| e.compacta) {
        Some(_) => HookAncla::Bien,
        None => HookAncla::SinCompactar(
            entradas
                .first()
                .map(|e| e.matcher.clone())
                .unwrap_or_default(),
        ),
    }
}

/// The one-line `--check` problem of the ancla hook, or `None` when fine.
fn mensaje_hook(path: &Path, project: &Path, estado: &HookAncla) -> Option<String> {
    let proyecto = relay_core::citar(&project.display().to_string());
    match estado {
        HookAncla::Bien => None,
        HookAncla::Falta => Some(format!(
            "falta el hook SessionStart de ancla: sin instalar en {} (corre `relay install {proyecto}`)",
            path.display(),
        )),
        HookAncla::Roto(binario) => Some(format!(
            "el hook SessionStart de ancla apunta a {binario}, que no existe: sin instalar en {} (corre `relay install {proyecto}`)",
            path.display(),
        )),
        HookAncla::SinCompactar(matcher) => Some(format!(
            "el hook SessionStart de ancla no corre tras compactar (matcher \"{matcher}\"): sin instalar en {} (corre `relay install {proyecto}`)",
            path.display(),
        )),
    }
}

/// What `--check` adds when a hook points at a deleted binary even though
/// the skill binary itself is missing (the omitted-plugin case): only the
/// broken hook is named there, a merely absent one keeps the omission.
pub fn hook_roto(project: &Path) -> Option<String> {
    let path = settings_path(project);
    let settings = read_settings_file(&path).ok()?;
    let estado = estado_hook_ancla(&settings, project);
    match estado {
        HookAncla::Roto(_) => mensaje_hook(&path, project, &estado),
        _ => None,
    }
}

/// Point every broken ancla hook that sits in a group firing after
/// compaction at the native binary, in place and in the no-console form.
/// Returns true when something was rewritten. A broken hook under a
/// matcher that never fires after compaction is not repaired in place:
/// [`aplicar_hook_ancla`] removes it and appends a fresh group instead.
fn reparar_hook_roto(
    root: &mut serde_json::Map<String, Value>,
    project: &Path,
    skill: &Path,
) -> bool {
    let grupos = root
        .get_mut("hooks")
        .and_then(Value::as_object_mut)
        .and_then(|hooks| hooks.get_mut("SessionStart"))
        .and_then(Value::as_array_mut);
    let Some(grupos) = grupos else {
        return false;
    };
    let mut reparado = false;
    for grupo in grupos {
        if !matcher_dispara_al_compactar(grupo.get("matcher")) {
            continue;
        }
        let hooks = grupo.get_mut("hooks").and_then(Value::as_array_mut);
        let Some(hooks) = hooks else {
            continue;
        };
        for hook in hooks {
            let roto = binario_de_hook_ancla(hook)
                .is_some_and(|b| token_points_at_missing_file(&b, project));
            if roto {
                if let Some(hook) = hook.as_object_mut() {
                    hook.insert("type".to_string(), Value::String("command".to_string()));
                    hook.insert(
                        "command".to_string(),
                        Value::String(relay_binary(skill).to_string_lossy().into_owned()),
                    );
                    hook.insert(
                        "args".to_string(),
                        serde_json::json!(["ancla", "${CLAUDE_PROJECT_DIR}"]),
                    );
                }
                reparado = true;
            }
        }
    }
    reparado
}

/// Remove every ancla hook sitting in a group whose matcher never fires
/// after compaction. Neighbour hooks and that group's matcher survive
/// untouched; only the old ancla hook comes out.
fn retirar_hooks_ancla_sin_compactar(root: &mut serde_json::Map<String, Value>) {
    let grupos = root
        .get_mut("hooks")
        .and_then(Value::as_object_mut)
        .and_then(|hooks| hooks.get_mut("SessionStart"))
        .and_then(Value::as_array_mut);
    let Some(grupos) = grupos else {
        return;
    };
    for grupo in grupos {
        if matcher_dispara_al_compactar(grupo.get("matcher")) {
            continue;
        }
        if let Some(hooks) = grupo.get_mut("hooks").and_then(Value::as_array_mut) {
            hooks.retain(|hook| binario_de_hook_ancla(hook).is_none());
        }
    }
}

/// Whether `root` already holds a working ancla hook that fires after
/// compaction, in either stored form.
fn queda_ancla_sana(root: &serde_json::Map<String, Value>, project: &Path) -> bool {
    let grupos = root
        .get("hooks")
        .and_then(|hooks| hooks.get("SessionStart"))
        .and_then(Value::as_array);
    grupos.is_some_and(|g| {
        entradas_en_grupos(g, project)
            .iter()
            .any(|e| e.compacta && !e.roto)
    })
}

/// Fuse the ancla SessionStart hook into `root`: keep a working one that
/// fires after compaction (either stored form), repair a broken one in
/// place when its group fires after compaction, take a hook under a
/// matcher that never fires there out of its group (neighbours and their
/// matcher untouched) and append a fresh group without `matcher` when no
/// healthy compact-firing hook remains. Every other group and key
/// survives untouched.
fn aplicar_hook_ancla(
    root: &mut serde_json::Map<String, Value>,
    project: &Path,
    skill: &Path,
    actual: &HookAncla,
) {
    if matches!(actual, HookAncla::Bien) {
        return;
    }
    reparar_hook_roto(root, project, skill);
    retirar_hooks_ancla_sin_compactar(root);
    if queda_ancla_sana(root, project) {
        return;
    }
    let hooks = root
        .entry("hooks".to_string())
        .or_insert_with(|| serde_json::json!({}));
    if !hooks.is_object() {
        *hooks = serde_json::json!({});
    }
    if let Some(hooks) = hooks.as_object_mut() {
        let grupos = hooks
            .entry("SessionStart".to_string())
            .or_insert_with(|| serde_json::json!([]));
        if !grupos.is_array() {
            *grupos = serde_json::json!([]);
        }
        if let Some(grupos) = grupos.as_array_mut() {
            grupos.push(serde_json::json!({
                "hooks": [hook_ancla(skill)],
            }));
        }
    }
}

/// Merge the plugin keys into `settings` in memory: the marketplace
/// directory (the installed skill), the enabled plugin, the ancla
/// SessionStart hook, and the native relay argv when the key is missing
/// or points at a missing file. Every other key and sibling entry is
/// preserved.
fn reconciled(settings: &Value, project: &Path, skill: &Path) -> (Value, Outcome) {
    let hook = estado_hook_ancla(settings, project);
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
        let corrected_env = match env.as_object_mut() {
            Some(env) => match env.get(RELAY_ENV) {
                Some(current) if !relay_points_at_missing_file(current, project) => None,
                current => {
                    let corrected = current.map(describe);
                    env.insert(RELAY_ENV.to_string(), native_value(skill));
                    corrected
                }
            },
            None => None,
        };
        aplicar_hook_ancla(root, project, skill, &hook);
        corrected_env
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

/// The installed rows behind `available` that a session can still load. A
/// row whose project folder is gone is left out: nobody opens it, and the
/// CLI cannot update it from a folder that does not exist.
fn stale_rows(file: &Path, available: &str) -> Vec<Installed> {
    installed_rows(file)
        .into_iter()
        .filter(|row| row.version != available)
        .filter(|row| row.project.as_deref().is_none_or(Path::is_dir))
        .collect()
}

/// `claude plugin update` arguments for one installed row.
fn update_args(installed: &Installed) -> Vec<&str> {
    let mut args = vec!["plugin", "update", PLUGIN_KEY];
    if !installed.scope.is_empty() {
        args.extend(["--scope", installed.scope.as_str()]);
    }
    args
}

/// Version half of `relay install --check`: every installed row must match
/// the skill's version. `None` when they agree or the skill declares none;
/// else one line with each stale copy, where it is and the command that
/// updates it.
pub fn estado_plugin(skill: &Path, file: Option<&Path>) -> Option<String> {
    let available = offered_version(skill)?;
    let stale: Vec<String> = stale_rows(file?, &available)
        .iter()
        .map(|row| {
            let command = format!("claude {}", update_args(row).join(" "));
            match &row.project {
                Some(project) => format!(
                    "instalado {} y disponible {available} en {} (corre en esa carpeta `{command}`)",
                    row.version,
                    project.display()
                ),
                None => format!(
                    "instalado {} y disponible {available} (corre `{command}`)",
                    row.version
                ),
            }
        })
        .collect();
    (!stale.is_empty()).then(|| stale.join("; "))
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
        cmd.args(update_args(installed)).args(["-y", "--json"]);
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
    let stale = stale_rows(file, &available);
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
    let path = settings_path(project);
    let settings = match read_settings_file(&path) {
        Ok(s) => s,
        Err(e) => return Some(e),
    };
    if let Some(problema) = mensaje_hook(&path, project, &estado_hook_ancla(&settings, project)) {
        return Some(problema);
    }
    if !relay_binary(skill).is_file() {
        return Some(format!("falta {}", relay_binary(skill).display()));
    }
    let (_, outcome) = reconciled(&settings, project, skill);
    outcome.changed.then(|| {
        format!(
            "{}: plugin buzon-relay sin instalar o desactualizado (corre `relay install {}`)",
            path.display(),
            relay_core::citar(&project.display().to_string())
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
    update_installed_in(Path::new(&skill_dir().ok()?))
}

/// [`update_installed`] for the skill at `skill`.
pub(crate) fn update_installed_in(skill: &Path) -> Option<String> {
    sync_installed(skill, &installed_file()?, &ClaudeCli)
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::expect_used)]
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn skill_with_binary(base: &Path) -> PathBuf {
        let skill = base.join("skill");
        std::fs::create_dir_all(skill.join("bin")).unwrap();
        std::fs::write(relay_binary(&skill), "").unwrap();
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
        assert_eq!(Path::new(&argv[0]), relay_binary(&skill).as_path());
        assert_eq!(after["env"]["OTRA"], "1", "sibling env keys survive");
        assert_eq!(
            after["hooks"]["SessionStart"][0], before["hooks"]["SessionStart"][0],
            "the unrelated SessionStart group survives"
        );
        assert_eq!(
            Path::new(
                after["hooks"]["SessionStart"][1]["hooks"][0]["command"]
                    .as_str()
                    .expect("command")
            ),
            relay_binary(&skill).as_path(),
            "no-console form: command is the bare binary"
        );
        assert_eq!(
            after["hooks"]["SessionStart"][1]["hooks"][0]["args"],
            serde_json::json!(["ancla", "${CLAUDE_PROJECT_DIR}"]),
            "no-console form: args carry ancla and the project dir"
        );
        assert!(
            after["hooks"]["SessionStart"][1].get("matcher").is_none(),
            "no matcher: the hook also fires after compaction"
        );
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
        assert_eq!(Path::new(&argv[0]), relay_binary(&skill).as_path());
        assert_eq!(after["env"]["OTRA"], "1");
        assert_eq!(
            after["hooks"]["SessionStart"].as_array().map(Vec::len),
            Some(1),
            "an empty SessionStart gains only the ancla group"
        );
        assert_eq!(
            after["hooks"]["SessionStart"][0]["hooks"][0],
            hook_ancla(&skill)
        );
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

    #[test]
    fn un_binario_con_espacios_se_guarda_sin_consola_y_se_reconoce() {
        let base = tempfile::tempdir().unwrap();
        let skill = base.path().join("con espacio").join("skill");
        std::fs::create_dir_all(skill.join("bin")).unwrap();
        std::fs::write(relay_binary(&skill), "").unwrap();
        let binario = relay_binary(&skill).display().to_string();
        // No-console form: the bare path (spaces included) is the JSON
        // string itself; no shell quoting is needed or wanted.
        let hook = hook_ancla(&skill);
        assert_eq!(hook["command"].as_str(), Some(binario.as_str()));
        assert_eq!(
            hook["args"],
            serde_json::json!(["ancla", "${CLAUDE_PROJECT_DIR}"])
        );
        assert_eq!(
            binario_de_hook_ancla(&hook).as_deref(),
            Some(binario.as_str())
        );
        // The legacy one-line form, quoted path included, still parses.
        let legacy = format!("\"{binario}\" ancla \"$CLAUDE_PROJECT_DIR\"");
        assert_eq!(
            binario_de_comando_ancla(&legacy).as_deref(),
            Some(binario.as_str())
        );
        let hook_legacy = serde_json::json!({"type": "command", "command": legacy});
        assert_eq!(
            binario_de_hook_ancla(&hook_legacy).as_deref(),
            Some(binario.as_str())
        );
    }

    #[test]
    fn estado_nombra_el_hook_ausente_y_ensure_repara_el_roto() {
        let base = tempfile::tempdir().unwrap();
        let skill = skill_with_binary(base.path());
        std::fs::create_dir_all(skill.join(".claude-plugin")).unwrap();
        std::fs::write(skill.join(".claude-plugin/marketplace.json"), "{}").unwrap();
        let project = base.path().join("proyecto");
        let borrado = base.path().join("borrado").join("relay");
        write_settings(
            &project,
            &serde_json::json!({
                "hooks": {"SessionStart": [{"matcher": "startup", "hooks": [
                    {"type": "command", "command": format!("{} ancla \"$CLAUDE_PROJECT_DIR\"", borrado.display())},
                    {"type": "command", "command": "otro"},
                ]}]},
            }),
        );
        let roto = estado(&project, &skill).expect("a broken hook is a problem");
        assert!(
            roto.contains("hook") && roto.contains("no existe"),
            "{roto}"
        );
        assert_eq!(hook_roto(&project).as_deref(), Some(roto.as_str()));
        ensure(&project, &skill).unwrap();
        let after = read_settings(&project);
        // The broken hook sat under matcher "startup", which never fires
        // after compaction: it comes out of that group (matcher and the
        // sibling hook untouched) and a fresh no-matcher group is added.
        assert_eq!(
            after["hooks"]["SessionStart"][0]["matcher"], "startup",
            "the neighbour group's matcher survives"
        );
        assert_eq!(
            after["hooks"]["SessionStart"][0]["hooks"]
                .as_array()
                .map(Vec::len),
            Some(1),
            "only the old ancla hook left the startup group: {after}"
        );
        assert_eq!(
            after["hooks"]["SessionStart"][0]["hooks"][0]["command"], "otro",
            "the sibling hook survives"
        );
        assert!(
            after["hooks"]["SessionStart"][1].get("matcher").is_none(),
            "the fresh group has no matcher: it fires after compaction"
        );
        assert_eq!(
            after["hooks"]["SessionStart"][1]["hooks"][0],
            hook_ancla(&skill),
            "the fresh hook uses the no-console form"
        );
        assert_eq!(estado(&project, &skill), None);
        let again = ensure(&project, &skill).unwrap();
        assert!(!again.changed, "a second pass does not duplicate the hook");
        // Without any ancla hook, estado names the missing one.
        write_settings(
            &project,
            &serde_json::json!({"hooks": {"SessionStart": []}}),
        );
        let falta = estado(&project, &skill).expect("a missing hook is a problem");
        assert!(
            falta.contains("falta el hook") && falta.contains("ancla"),
            "{falta}"
        );
        assert_eq!(
            hook_roto(&project),
            None,
            "a missing hook is not the broken case"
        );
    }

    /// COMANDOS-COPIABLES 1: el proyecto dentro de `relay install …`
    /// va citado para la shell (espacio y apóstrofo); la ruta de
    /// settings fuera del comando queda tal cual.
    #[test]
    fn mensaje_hook_cita_el_proyecto_dentro_del_comando_sugerido() {
        let path = Path::new("/tmp/proyecto de D'Paolo/app/.claude/settings.local.json");
        let project = Path::new("/tmp/proyecto de D'Paolo/app viaje");
        let mensaje = mensaje_hook(path, project, &HookAncla::Falta).expect("falta el hook");
        assert!(
            mensaje.contains("corre `relay install '/tmp/proyecto de D'\\''Paolo/app viaje'`"),
            "el proyecto debe ir citado en el comando: {mensaje}"
        );
        assert!(
            mensaje.contains(&format!("sin instalar en {}", path.display())),
            "fuera del comando la ruta va tal cual: {mensaje}"
        );
    }

    #[test]
    fn un_hook_solo_startup_sano_no_cuenta_y_ensure_lo_mueve_sin_tocar_vecinos() {
        let base = tempfile::tempdir().unwrap();
        let skill = skill_with_binary(base.path());
        std::fs::create_dir_all(skill.join(".claude-plugin")).unwrap();
        std::fs::write(skill.join(".claude-plugin/marketplace.json"), "{}").unwrap();
        let project = base.path().join("proyecto");
        let binario = relay_binary(&skill);
        // Healthy binary, but under matcher "startup" alone it never
        // fires after compaction: not installed for our purposes.
        write_settings(
            &project,
            &serde_json::json!({
                "hooks": {"SessionStart": [{"matcher": "startup", "hooks": [
                    {"type": "command", "command": format!("{} ancla \"$CLAUDE_PROJECT_DIR\"", binario.display())},
                    {"type": "command", "command": "otro"},
                ]}]},
            }),
        );
        let problema = estado(&project, &skill).expect("startup-only is a problem");
        assert!(
            problema.contains("compactar") && problema.contains("startup"),
            "{problema}"
        );
        ensure(&project, &skill).unwrap();
        let after = read_settings(&project);
        assert_eq!(
            after["hooks"]["SessionStart"][0]["matcher"], "startup",
            "the neighbour group keeps its matcher"
        );
        assert_eq!(
            after["hooks"]["SessionStart"][0]["hooks"],
            serde_json::json!([{"type": "command", "command": "otro"}]),
            "only the old ancla hook left; the neighbour stays: {after}"
        );
        assert!(
            after["hooks"]["SessionStart"][1].get("matcher").is_none(),
            "the fresh group fires after compaction too"
        );
        assert_eq!(estado(&project, &skill), None);
        let again = ensure(&project, &skill).unwrap();
        assert!(!again.changed, "a second pass does not duplicate the hook");
    }

    #[test]
    fn legacy_y_nueva_forma_sanos_se_reconocen_cuando_disparan_al_compactar() {
        let base = tempfile::tempdir().unwrap();
        let skill = skill_with_binary(base.path());
        let project = base.path().join("proyecto");
        let binario = relay_binary(&skill).display().to_string();
        let legacy = format!("{binario} ancla \"$CLAUDE_PROJECT_DIR\"");
        let sano = |settings: &Value| estado_hook_ancla(settings, &project);
        // Legacy one-line form, no matcher.
        assert_eq!(
            sano(&serde_json::json!({"hooks": {"SessionStart": [
                {"hooks": [{"type": "command", "command": legacy}]},
            ]}})),
            HookAncla::Bien
        );
        // Legacy form under matcher "compact", and "startup|compact".
        for matcher in ["compact", "startup|compact"] {
            assert_eq!(
                sano(&serde_json::json!({"hooks": {"SessionStart": [
                    {"matcher": matcher, "hooks": [{"type": "command", "command": legacy}]},
                ]}})),
                HookAncla::Bien,
                "matcher {matcher} fires after compaction"
            );
        }
        // No-console form, no matcher.
        assert_eq!(
            sano(&serde_json::json!({"hooks": {"SessionStart": [
                {"hooks": [hook_ancla(&skill)]},
            ]}})),
            HookAncla::Bien
        );
        // Legacy form under "startup" alone: present but never compacts.
        assert_eq!(
            sano(&serde_json::json!({"hooks": {"SessionStart": [
                {"matcher": "startup", "hooks": [{"type": "command", "command": legacy}]},
            ]}})),
            HookAncla::SinCompactar("startup".to_string())
        );
        // Ensure does not duplicate a healthy legacy hook.
        write_settings(
            &project,
            &serde_json::json!({"hooks": {"SessionStart": [
                {"hooks": [{"type": "command", "command": legacy}]},
            ]}}),
        );
        ensure(&project, &skill).unwrap();
        let after = read_settings(&project);
        assert_eq!(
            after["hooks"]["SessionStart"].as_array().map(Vec::len),
            Some(1),
            "the legacy hook is kept, not duplicated: {after}"
        );
        assert_eq!(
            after["hooks"]["SessionStart"][0]["hooks"][0]["command"], legacy,
            "the legacy hook object is untouched"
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
        let project = base.path().to_string_lossy().into_owned();
        let skill = skill_with_plugin(base.path(), "0.3.2");
        let file = write_installed(base.path(), &[("project", Some(&project), "0.3.0")]);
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
        let project = base.path().to_string_lossy().into_owned();
        let skill = skill_with_plugin(base.path(), "0.3.2");
        let file = write_installed(base.path(), &[("local", Some(&project), "0.3.2")]);
        let cli = DobleCli::default();
        assert_eq!(sync_installed(&skill, &file, &cli), None);
        assert!(cli.0.borrow().is_empty(), "no update for a matching row");
    }

    #[test]
    fn every_installed_row_is_updated_and_the_oldest_is_named() {
        let base = tempfile::tempdir().unwrap();
        let project = base.path().to_string_lossy().into_owned();
        let skill = skill_with_plugin(base.path(), "0.3.2");
        let file = write_installed(
            base.path(),
            &[
                ("project", Some(&project), "0.3.0"),
                ("local", Some(&project), "0.2.0"),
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
        let project = base.path().to_string_lossy().into_owned();
        let skill = skill_with_plugin(base.path(), "0.3.2");
        let file = write_installed(base.path(), &[("project", Some(&project), "0.3.0")]);
        let problema = estado_plugin(&skill, Some(&file)).expect("a stale copy is a problem");
        assert!(
            problema.contains("0.3.0") && problema.contains("0.3.2"),
            "{problema}"
        );
        assert!(
            problema.contains(&project)
                && problema
                    .contains("claude plugin update buzon-relay@agent-relay --scope project"),
            "it names the folder and the command that finishes it: {problema}"
        );
        let file = write_installed(base.path(), &[("project", Some(&project), "0.3.2")]);
        assert_eq!(estado_plugin(&skill, Some(&file)), None);
    }

    /// A project folder that was moved or deleted leaves its row behind: no
    /// session loads it and the CLI cannot update it, so it must not keep
    /// every other project's check red forever.
    #[test]
    fn a_row_of_a_deleted_project_is_neither_updated_nor_reported() {
        let base = tempfile::tempdir().unwrap();
        let skill = skill_with_plugin(base.path(), "0.3.2");
        let gone = base.path().join("gone").to_string_lossy().into_owned();
        let file = write_installed(
            base.path(),
            &[("local", Some(&gone), "0.3.0"), ("user", None, "0.3.2")],
        );
        let cli = DobleCli::default();
        assert_eq!(sync_installed(&skill, &file, &cli), None);
        assert!(cli.0.borrow().is_empty());
        assert_eq!(estado_plugin(&skill, Some(&file)), None);
        let file = write_installed(base.path(), &[("user", None, "0.3.0")]);
        assert!(
            estado_plugin(&skill, Some(&file)).is_some(),
            "user scope has no folder"
        );
    }
}
