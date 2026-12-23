//! How the launcher starts an opencode dev (RUST-91A-LANZADOR): ports the
//! command of `adapters/opencode/lanzar.py::lanzar`, its read-only profile and
//! `harness._session_id`. Running the process lives with the launcher.

use serde_json::{json, Value};

/// Agent of the read-only profile: no tool but writing its declared output.
pub const AGENTE_SOLO_LECTURA: &str = "caza-solo-lectura";
/// Profile name a request carries to get [`AGENTE_SOLO_LECTURA`].
pub const SOLO_LECTURA: &str = "solo_lectura";

/// Tokens of conversation kept free below the model's window before
/// automatic compaction (TURNOS-AGRUPADOS): opencode compacts once the
/// conversation fills the window minus this buffer, so a dev session stays
/// usable around 100k. A buffer at or above the window is ignored and the
/// default (15 %, at least 16k) applies.
pub const COMPACTACION_BUFFER_TOKENS: u32 = 100_000;

/// One MCP server a `[mapa] herramientas` name starts: the server name and
/// its argv. The core only passes names; the adapter knows its harness's
/// config shape and how each map tool speaks MCP. Unknown names are skipped
/// (fail-open: the launch never depends on a tool being installed).
fn servidor_mcp(herramienta: &str) -> Option<(&'static str, &'static [&'static str])> {
    match herramienta.trim().to_lowercase().as_str() {
        "mcview" => Some(("mcview", &["mcview", "--mcp"])),
        "codegraph" => Some(("codegraph", &["codegraph", "serve", "--mcp"])),
        _ => None,
    }
}

/// The `mcp` block for the declared map tools: one enabled local server per
/// known tool, in the project's order and once per repeated name.
fn mcp_de(herramientas: &[String]) -> Value {
    let mut servidores = serde_json::Map::new();
    for h in herramientas {
        if let Some((nombre, argv)) = servidor_mcp(h) {
            servidores
                .entry(nombre.to_string())
                .or_insert_with(|| json!({"type": "local", "command": argv, "enabled": true}));
        }
    }
    Value::Object(servidores)
}

/// `OPENCODE_CONFIG_CONTENT` of a dev launch: the compaction buffer plus the
/// MCP servers of `herramientas` (`[mapa] herramientas`). Merged over the
/// file config (later sources win on shared keys, the rest is preserved),
/// never a replacement.
#[must_use]
pub fn config_lanzamiento(herramientas: &[String]) -> String {
    let mut config = json!({"compaction": {"buffer": COMPACTACION_BUFFER_TOKENS}});
    let mcp = mcp_de(herramientas);
    if mcp.as_object().is_some_and(|m| !m.is_empty()) {
        config["mcp"] = mcp;
    }
    config.to_string()
}

/// `OPENCODE_CONFIG_CONTENT` of the read-only profile: every action denied
/// but editing `expected`.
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

/// The argv (without the prompt) that starts the dev titled `titulo`, with
/// the MCP servers of `herramientas` in its config.
///
/// Every launch runs on a private server (`--standalone`), never on the
/// shared background service (TMP-DEV-SE-ACUMULA): a service shell would
/// inherit the service process's environment, so the dev's own `TMPDIR`
/// (inside its worktree, `recursos::dev_tmpdir`) and the allowlisted child
/// env the launcher resolved would not be what its shell sees. With a
/// private server the client process the launcher spawned — `env_clear`
/// plus exactly that env — is the server, so its env is the shell's by
/// construction.
///
/// With the read-only `perfil`, `expected` (the output path) is required and
/// no MCP server is added: that profile allows nothing but its output.
pub fn comando(
    binario: &str,
    titulo: &str,
    perfil: Option<&str>,
    expected: Option<&str>,
    herramientas: &[String],
) -> Result<Vec<String>, String> {
    let banderas = ["--title", titulo, "--format", "json"].map(str::to_string);
    if perfil != Some(SOLO_LECTURA) {
        return Ok([
            vec![
                "env".to_string(),
                format!(
                    "OPENCODE_CONFIG_CONTENT={}",
                    config_lanzamiento(herramientas)
                ),
                binario.to_string(),
                "--standalone".to_string(),
                "run".into(),
            ],
            banderas.to_vec(),
        ]
        .concat());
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

/// Whether `sid` is an opencode session id (`ses_…`): the one rule that
/// reads a launch without a recorded harness.
#[must_use]
pub fn es_sesion_opencode(sid: &str) -> bool {
    sid.starts_with("ses_")
}

/// The `ses_…` id of one `--format json` stdout line, if it carries one.
#[must_use]
pub fn sesion_de_linea(linea: &str) -> Option<String> {
    let evento: Value = serde_json::from_str(linea).ok()?;
    let sid = evento.get("sessionID")?.as_str()?;
    es_sesion_opencode(sid).then(|| sid.to_string())
}

/// Whether `modelo` is one of the lines `opencode models` printed. A
/// `#variant` suffix selects a variant of the same model, so the base id
/// counts as offered; the comparison never guesses a provider.
#[must_use]
pub fn modelos_contiene(salida: &str, modelo: &str) -> bool {
    let base = modelo.split('#').next().unwrap_or(modelo);
    salida
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .any(|l| l == modelo || l == base)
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
    /// Project model, if it pins one (claude: `--model`; grok: `-m`).
    pub modelo: Option<&'a str>,
    /// Working directory the CLI runs in (grok: `--cwd`); the launcher already
    /// sets the child's cwd, so a harness that repeats it only does so when
    /// its own CLI needs the flag.
    pub directorio: Option<&'a str>,
    /// Map tools the project declares (`[mapa] herramientas`), by the
    /// names the config uses: the adapter registers them in its harness's
    /// config where that harness supports MCP servers.
    pub herramientas: &'a [String],
}

/// The only per-harness part of a launch: one launcher
/// ([`crate::arrancar::arrancar`]), n adapters.
pub trait Lanzar {
    /// The argv (without the prompt) that starts the dev.
    fn comando(&self, a: &Arranque) -> Result<Vec<String>, String>;
    /// The argv (without the prompt) of ONE minimal foreground call: it
    /// answers once on stdout and exits, leaving no session alive. The
    /// default is the launch argv; an adapter whose launch runs in the
    /// background replaces it with its single-response mode, so a probe
    /// (setup `--probar`) never mistakes a background handoff for an
    /// answered call and never leaves a session running.
    fn comando_minimo(&self, a: &Arranque) -> Result<Vec<String>, String> {
        self.comando(a)
    }
    /// The session id one stdout line carries, if any.
    fn sesion_de_linea(&self, linea: &str) -> Option<String>;
    /// The session id the argv already fixes, if any (`--session-id`):
    /// the launcher takes it at spawn instead of waiting for output.
    fn sesion_del_comando(&self, _cmd: &[String]) -> Option<String> {
        None
    }
    /// Whether the harness offers `modelo`: `Some(false)` refuses the
    /// launch, `None` means the harness cannot answer and nothing blocks.
    fn ofrece_modelo(&self, _modelo: &str) -> Option<bool> {
        None
    }
    /// Whether the CLI output says this provider's quota ran out (the text
    /// lives only in the adapter; the core gets a yes or no).
    fn cuota_agotada(&self, _salida: &str) -> bool {
        false
    }
    /// Why no usable session came out (LANZAMIENTO-SIN-DEV): the adapter's
    /// signs, translated to the nucleus enum. The opencode service down is
    /// not a dev failure; the engine only sees the typed cause.
    fn causa(&self, falla: &crate::arrancar::SinSesion) -> relay_core::evento::CausaCaida {
        crate::arrancar::causa_de_lanzamiento(falla, &[])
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
        let mut cmd = comando(a.binario, a.titulo, a.perfil, a.expected, a.herramientas)?;
        if let Some(modelo) = a.modelo.filter(|m| !m.is_empty()) {
            cmd.push("--model".to_string());
            cmd.push(modelo.to_string());
        }
        Ok(cmd)
    }
    fn sesion_de_linea(&self, linea: &str) -> Option<String> {
        sesion_de_linea(linea)
    }
    fn ofrece_modelo(&self, modelo: &str) -> Option<bool> {
        // `opencode models` probes a listening service and restarts it when
        // busy, cutting every live dev (2026-12-17 19:45: one call before a
        // launch, ECONNRESET in the devs). With a service up the model goes
        // unchecked (`None` refuses nothing); without one the CLI is safe.
        if crate::harness_opencode::servicio_escucha() {
            return None;
        }
        let salida = std::process::Command::new(binario())
            .arg("models")
            .stdin(std::process::Stdio::null())
            .output()
            .ok()?;
        salida
            .status
            .success()
            .then(|| modelos_contiene(&String::from_utf8_lossy(&salida.stdout), modelo))
    }
    fn cuota_agotada(&self, salida: &str) -> bool {
        salida.to_lowercase().contains("usage limit reached")
    }
}
