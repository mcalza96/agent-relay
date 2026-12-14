//! How the launcher starts an opencode dev (RUST-91A-LANZADOR): ports the
//! command of `adapters/opencode/lanzar.py::lanzar`, its read-only profile and
//! `harness._session_id`. Running the process lives with the launcher.

use serde_json::{json, Value};

/// Agent of the read-only profile: no tool but writing its declared output.
pub const AGENTE_SOLO_LECTURA: &str = "caza-solo-lectura";
/// Profile name a request carries to get [`AGENTE_SOLO_LECTURA`].
pub const SOLO_LECTURA: &str = "solo_lectura";

/// Free context-room below the model window before opencode compacts
/// (TURNOS-AGRUPADOS, ~100k): automatic compaction starts once the
/// conversation reaches the window minus this buffer, so a 200k-window dev
/// compacts around 100k instead of growing to 177k (p90 measured). A token
/// count, not a share: one setting fits every window without per-model math.
pub const COMPACTACION_BUFFER_TOKENS: u64 = 100_000;

/// Inline `OPENCODE_CONFIG_CONTENT` merged over every config file (opencode
/// merges, never replaces): only the `compaction` key is overridden.
#[must_use]
pub fn config_compactacion() -> String {
    serde_json::json!({"compaction": {"buffer": COMPACTACION_BUFFER_TOKENS}}).to_string()
}

/// `OPENCODE_CONFIG_CONTENT` of the read-only profile: every action denied
/// but editing `expected`. Carries the compaction buffer too (single source:
/// the `env VAR=...` prefix wins over the launcher environment).
#[must_use]
pub fn config_solo_lectura(expected: &str) -> String {
    let regla = |accion: &str, recurso: &str, efecto: &str| json!({"action": accion, "resource": recurso, "effect": efecto});
    let reglas = vec![
        regla("edit", "*", "deny"),
        regla("shell", "*", "deny"),
        regla("webfetch", "*", "deny"),
        regla("websearch", "*", "deny"),
        regla("subagent", "*", "deny"),
        regla("edit", expected, "allow"),
    ];
    let agente = json!({"description": "Caza bugs de solo lectura", "mode": "primary", "permissions": reglas});
    json!({"agents": {AGENTE_SOLO_LECTURA: agente}, "compaction": {"buffer": COMPACTACION_BUFFER_TOKENS}}).to_string()
}

/// The argv (without the prompt) that starts the dev titled `titulo`.
///
/// With the read-only `perfil`, `expected` (the output path) is required.
pub fn comando(
    binario: &str,
    titulo: &str,
    perfil: Option<&str>,
    expected: Option<&str>,
) -> Result<Vec<String>, String> {
    let banderas = ["--title", titulo, "--format", "json"].map(str::to_string);
    if perfil != Some(SOLO_LECTURA) {
        return Ok([vec![binario.to_string(), "run".into()], banderas.to_vec()].concat());
    }
    let expected = expected
        .filter(|e| !e.is_empty())
        .ok_or("the solo_lectura profile needs its expected output path")?;
    let mut cmd = vec![
        "env".to_string(),
        format!("OPENCODE_CONFIG_CONTENT={}", config_solo_lectura(expected)),
    ];
    cmd.extend(
        [
            binario,
            "--standalone",
            "run",
            "--agent",
            AGENTE_SOLO_LECTURA,
        ]
        .map(str::to_string),
    );
    cmd.extend(banderas);
    Ok(cmd)
}

/// The `ses_…` id of one `--format json` stdout line, if it carries one.
#[must_use]
pub fn sesion_de_linea(linea: &str) -> Option<String> {
    let evento: Value = serde_json::from_str(linea).ok()?;
    let sid = evento.get("sessionID")?.as_str()?;
    sid.starts_with("ses_").then(|| sid.to_string())
}

/// What a request asks the launcher to start.
#[derive(Debug, Clone, Default)]
pub struct Arranque<'a> {
    pub binario: &'a str,
    pub titulo: &'a str,
    pub perfil: Option<&'a str>,
    pub expected: Option<&'a str>,
    /// Mailbox the dev reports to (claude: `AGENT_RELAY_BUZON`).
    pub buzon: &'a str,
    /// Project model, if it pins one (claude: `--model`).
    pub modelo: Option<&'a str>,
}

/// The only per-harness part of a launch: one launcher
/// ([`crate::arrancar::arrancar`]), n adapters.
pub trait Lanzar {
    /// The argv (without the prompt) that starts the dev.
    fn comando(&self, a: &Arranque) -> Result<Vec<String>, String>;
    /// The session id one stdout line carries, if any.
    fn sesion_de_linea(&self, linea: &str) -> Option<String>;
    /// Whether the CLI output says this provider's quota ran out (the text
    /// lives only in the adapter; the core gets a yes or no).
    fn cuota_agotada(&self, _salida: &str) -> bool {
        false
    }

    /// Extra child-environment entries of a launch (TURNOS-AGRUPADOS): the
    /// adapter's per-launch settings, applied after the project's
    /// `[entorno_dev]` with launcher-wins. Empty by default, so adapters
    /// without launch settings keep compiling and change nothing.
    fn env_extra(&self) -> Vec<(String, String)> {
        Vec::new()
    }
}

/// The opencode CLI: on `PATH`, else `~/.opencode/bin/opencode`.
#[must_use]
pub fn binario() -> String {
    std::env::var_os("PATH")
        .and_then(|p| {
            std::env::split_paths(&p)
                .map(|d| d.join("opencode"))
                .find(|f| f.is_file())
        })
        .unwrap_or_else(|| {
            relay_core::entorno::casa()
                .unwrap_or_default()
                .join(".opencode/bin/opencode")
        })
        .to_string_lossy()
        .into_owned()
}

/// The opencode adapter of [`Lanzar`].
pub struct LanzarOpencode;

impl Lanzar for LanzarOpencode {
    fn comando(&self, a: &Arranque) -> Result<Vec<String>, String> {
        comando(a.binario, a.titulo, a.perfil, a.expected)
    }
    fn sesion_de_linea(&self, linea: &str) -> Option<String> {
        sesion_de_linea(linea)
    }
    fn cuota_agotada(&self, salida: &str) -> bool {
        salida.to_lowercase().contains("usage limit reached")
    }
    /// The compaction buffer every opencode dev launches with
    /// (TURNOS-AGRUPADOS): `OPENCODE_CONFIG_CONTENT` merges over every config
    /// file, so only `compaction` is overridden and the user's model, MCPs
    /// and permissions stay. The solo_lectura profile carries the same key
    /// in its own inline config instead (its `env` prefix wins there).
    fn env_extra(&self) -> Vec<(String, String)> {
        vec![("OPENCODE_CONFIG_CONTENT".to_string(), config_compactacion())]
    }
}
