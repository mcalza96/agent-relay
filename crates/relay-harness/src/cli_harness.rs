//! One CLI harness for the claude, codex and grok adapters (RUST-91C-CLAUDE-CODEX).
//!
//! Ports the launch paths of `adapters/claude/{harness,wake}.py`,
//! `adapters/codex/{harness,wake}.py` and the grok CLI shape of the ticket:
//! a single [`CliHarness`] parametrized by binary and flags, with one
//! instance per adapter ([`CliHarness::claude`], [`CliHarness::codex`] and
//! [`CliHarness::grok`]). The hooks stay in JS; only argv shapes port.
//!
//! The two Python harnesses share nothing but their wake entry point, and
//! the launch argv is where they differ (claude `--bg` with a guard hook vs
//! codex `exec` with sandbox flags). Everything harness-specific arrives
//! injected: the binary, the hook path and the agent lookup on construction,
//! the session registry through [`CliHarness::nucleo_mut`]. No `std::env`,
//! no clock, no processes here: spawning lives in [`crate::arrancar`].
//!
//! Intentional diffs against the Python (see the ticket report):
//! - codex launch drops `-C <dir>`: the launcher already runs the CLI with
//!   its working directory on the project, so the flag repeats the cwd.
//! - `cuota_agotada` answers yes or no; the resume time the Python computed
//!   from the message stays with the engine (`CUOTA_REANUDAR_MIN`).
//! - waking and reading the store live with the launcher, not the adapter.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use relay_core::proceso::{Detencion, Fuente};

use crate::ficticio::Ficticio;
use crate::lanzar_opencode::{Arranque, Lanzar};
use crate::trait_harness::Harness;

/// Which CLI this harness drives: flags and session-id shapes differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sabor {
    /// `claude --bg` with the shared guard as a `PreToolUse` hook.
    Claude,
    /// `codex exec` with the sandbox bypass flags.
    Codex,
    /// `grok -p` headless with the shared guard in grok's hooks directory.
    Grok,
}

/// Default codex model (`MODELO_POR_DEFECTO`).
pub const MODELO_CODEX: &str = "gpt-6-luna";

/// Auto-compact window of a claude dev session (TURNOS-AGRUPADOS): the
/// conversation compacts automatically at this size (the least the
/// `--autocompact` flag accepts), so a dev session stays usable around 100k.
pub const AUTOCOMPACT_CLAUDE: &str = "100k";

/// Token threshold of automatic history compaction of a codex dev session
/// (TURNOS-AGRUPADOS): codex takes the lower of this and 90 % of the window,
/// so it only ever brings compaction earlier, around 100k.
pub const LIMITE_AUTOCOMPACT_CODEX: u32 = 100_000;

/// Sandbox flags shared by codex launch and wake (`_sandbox_flags`).
pub const SANDBOX_CODEX: &[&str] = &["--dangerously-bypass-approvals-and-sandbox"];

/// Tools the claude guard hook watches (`_MATCHER`).
pub const MATCHER_CLAUDE: &str = "Edit|Write|MultiEdit|Bash";

/// Tools the grok guard hook watches: grok's matcher maps these Claude names
/// to `run_terminal_command`, `read_file` and `search_replace`/`write`.
pub const MATCHER_GROK: &str = "Bash|Read|Edit|Write";

/// Permission mode of a grok dev: always-approve, so the `PreToolUse` hook is
/// the only gate (deny rules and hooks still apply, 22-permissions-and-safety).
pub const PERMISO_GROK: &str = "bypassPermissions";

/// Resolves a short agent id to its full session id.
pub type BuscarAgente = Box<dyn Fn(&str) -> Option<String>>;

/// One parametrized CLI harness: binary plus flags, one instance per adapter.
pub struct CliHarness {
    sabor: Sabor,
    binario: String,
    hook_js: Option<PathBuf>,
    agente: Option<BuscarAgente>,
    sesiones: Ficticio,
    /// The dev process the receipt recorded (`dev: {pid, inicio}`), when it
    /// has one: what a harness without a session interrupt can stop.
    proceso: Option<(u32, u64)>,
    /// grok's hooks directory; `None` resolves `$GROK_HOME/hooks` or
    /// `~/.grok/hooks` at launch (tests point it at a temp dir).
    hooks_grok: Option<PathBuf>,
}

impl CliHarness {
    /// The claude instance: `hook.js` of the installed skill plus the
    /// `claude agents --json` lookup for `claude logs <short id>` lines.
    pub fn claude(binario: &str, hook_js: PathBuf, agente: BuscarAgente) -> Self {
        Self {
            sabor: Sabor::Claude,
            binario: binario.to_string(),
            hook_js: Some(hook_js),
            agente: Some(agente),
            sesiones: Ficticio::nuevo(),
            proceso: None,
            hooks_grok: None,
        }
    }

    /// The codex instance: no hook (guard is `no-soporta`, M-1825) and no
    /// agent lookup (`thread.started` lines carry the thread id).
    pub fn codex(binario: &str) -> Self {
        Self {
            sabor: Sabor::Codex,
            binario: binario.to_string(),
            hook_js: None,
            agente: None,
            sesiones: Ficticio::nuevo(),
            proceso: None,
            hooks_grok: None,
        }
    }

    /// The grok instance: headless `grok -p`; the launch installs the shared
    /// guard as a file hook (see [`instalar_guard_grok`]).
    pub fn grok(binario: &str, hook_js: PathBuf) -> Self {
        Self {
            sabor: Sabor::Grok,
            binario: binario.to_string(),
            hook_js: Some(hook_js),
            agente: None,
            sesiones: Ficticio::nuevo(),
            proceso: None,
            hooks_grok: None,
        }
    }

    /// Installs the grok guard file in `dir` instead of grok's own hooks
    /// directory.
    #[must_use]
    pub fn con_hooks_grok(mut self, dir: PathBuf) -> Self {
        self.hooks_grok = Some(dir);
        self
    }

    /// The dev process the receipt recorded (`dev: {pid, inicio}`): the only
    /// thing a harness without a session interrupt can stop with proof.
    #[must_use]
    pub fn con_proceso(mut self, proceso: Option<(u32, u64)>) -> Self {
        self.proceso = proceso;
        self
    }

    /// Which CLI this instance drives.
    #[must_use]
    pub fn sabor(&self) -> Sabor {
        self.sabor
    }

    /// The injected session registry backing the [`Harness`] contract:
    /// tests preload the contract fixture here, production wires the store.
    pub fn nucleo_mut(&mut self) -> &mut Ficticio {
        &mut self.sesiones
    }

    /// The `node` command running the adapter hook entry on stdin payload.
    fn hook(&self) -> String {
        match self.sabor {
            Sabor::Grok => hook_grok(self.hook_js.as_deref().unwrap_or(Path::new(""))),
            _ => hook_claude(self.hook_js.as_deref().unwrap_or(Path::new(""))),
        }
    }
}

/// The `node` command running the claude adapter hook entry on stdin payload.
#[must_use]
pub fn hook_claude(hook_js: &Path) -> String {
    node_entrada(
        hook_js,
        "// guard-puerto (reglas compartidas): enforceStatusSoloStatuspy sobre \
         eventoDesdeClaude / hookClaudeGuard (shell_guard.js)\n",
        "guard",
    )
}

/// `node -e` importing `hook_js` and running its default export's
/// `entrada` on the stdin payload, quoted for the hook's `sh -c`. The one
/// builder of every adapter hook command.
fn node_entrada(hook_js: &Path, nota: &str, entrada: &str) -> String {
    let uri = format!("file://{}", hook_js.display());
    let js = format!(
        "{nota}const g = await import({}); g.default.{entrada}();",
        json!(uri)
    );
    format!(
        "node --input-type=module -e '{}'",
        js.replace('\'', r"'\''")
    )
}

/// The `node` command running the grok adapter hook entry on stdin payload
/// (its `guard` reads grok's camelCase event and applies the shared rules).
#[must_use]
pub fn hook_grok(hook_js: &Path) -> String {
    node_entrada(
        hook_js,
        "// guard-puerto (reglas compartidas): eventoDesdePayload sobre el \
         payload de grok; aplicarReglasCompartidas en adapters/lib\n",
        "guard",
    )
}

/// The session id of a JSON line under any of the CLI's three spellings.
#[must_use]
pub fn sesion_json(linea: &str) -> Option<String> {
    let e: Value = serde_json::from_str(linea).ok()?;
    ["session_id", "sessionId", "sessionID"]
        .iter()
        .find_map(|k| {
            e.get(*k)?
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
}

/// The thread id of a `thread.started` rollout line (`codex::_session_id`).
#[must_use]
pub fn sesion_hilo(linea: &str) -> Option<String> {
    let evento: Value = serde_json::from_str(linea).ok()?;
    (evento.get("type")?.as_str()? == "thread.started")
        .then(|| evento.get("thread_id")?.as_str())
        .flatten()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// The session id of a claude stdout line: JSON first, then
/// `claude logs <short id>` resolved through `agente`.
#[must_use]
pub fn sesion_claude(linea: &str, agente: &BuscarAgente) -> Option<String> {
    sesion_json(linea).or_else(|| {
        let corto = linea
            .split("claude logs ")
            .nth(1)?
            .split_whitespace()
            .next()?;
        agente(corto)
    })
}

/// The claude hook events whose entry reports the agent's own state
/// through `relay borde` (ESTADO-POR-HOOKS); `adapters/claude/hook.js`
/// maps each one to `working`, `idle` or the terminal `ended`.
pub const EVENTOS_ESTADO_CLAUDE: [&str; 5] = [
    "SessionStart",
    "UserPromptSubmit",
    "Stop",
    "StopFailure",
    "SessionEnd",
];

/// The `node` command running the claude adapter's state report on its
/// stdin payload. `$PPID`, read by the hook's own shell, is the claude
/// process: the core stores it with its start time.
#[must_use]
pub fn hook_claude_reporte(hook_js: &Path) -> String {
    format!(
        "AGENT_RELAY_HOOK_PID=$PPID {}",
        node_entrada(hook_js, "", "reporte")
    )
}

/// The argv (without the prompt) starting the claude dev titled `titulo`:
/// `hook` guards every tool call, `reporte` answers the state events.
pub fn comando_claude(
    binario: &str,
    titulo: &str,
    buzon: &str,
    modelo: Option<&str>,
    hook: &str,
    reporte: &str,
) -> Vec<String> {
    let gancho = json!({"type": "command", "command": hook});
    let mut hooks = serde_json::Map::new();
    hooks.insert(
        "PreToolUse".into(),
        json!([{"matcher": MATCHER_CLAUDE, "hooks": [gancho]}]),
    );
    for evento in EVENTOS_ESTADO_CLAUDE {
        hooks.insert(
            evento.into(),
            json!([{"hooks": [{"type": "command", "command": reporte}]}]),
        );
    }
    let ajustes = json!({
        "env": {"AGENT_RELAY_BUZON": buzon},
        "hooks": hooks,
    });
    let mut cmd = [binario, "--bg", "-n", titulo, "--settings"]
        .map(str::to_string)
        .to_vec();
    cmd.push(ajustes.to_string());
    cmd.extend(["--autocompact".to_string(), AUTOCOMPACT_CLAUDE.to_string()]);
    if let Some(m) = modelo.filter(|m| !m.is_empty()) {
        cmd.extend(["--model".to_string(), m.to_string()]);
    }
    cmd
}

/// The argv of ONE foreground claude call (without the prompt): print
/// mode (`-p`) answers once on stdout and exits, leaving no `--bg`
/// session alive. The setup model probe speaks through here, never
/// through [`comando_claude`]: a `--bg` spawn returning at once proves
/// nothing about the model.
pub fn comando_claude_una_respuesta(binario: &str, modelo: Option<&str>) -> Vec<String> {
    let mut cmd = [binario, "-p"].map(str::to_string).to_vec();
    if let Some(m) = modelo.filter(|m| !m.is_empty()) {
        cmd.extend(["--model".to_string(), m.to_string()]);
    }
    cmd
}

/// The argv (without the prompt) starting the codex dev on `modelo`.
pub fn comando_codex(binario: &str, modelo: Option<&str>) -> Vec<String> {
    let mut cmd = [
        binario,
        "exec",
        "--json",
        "-m",
        modelo.filter(|m| !m.is_empty()).unwrap_or(MODELO_CODEX),
    ]
    .map(str::to_string)
    .to_vec();
    cmd.extend(SANDBOX_CODEX.iter().map(|f| (*f).to_string()));
    cmd.extend([
        "-c".to_string(),
        format!("model_auto_compact_token_limit={LIMITE_AUTOCOMPACT_CODEX}"),
    ]);
    cmd
}

/// A fresh UUID-shaped session id for `grok --session-id`: the CLI fixes the
/// id of a new conversation, so the launcher knows it before reading stdout.
/// Time, pid and a counter make it unique without a dependency; only the
/// shape is a contract (the CLI owns the id afterwards).
#[must_use]
pub fn uuid_sesion() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static CONTADOR: AtomicU64 = AtomicU64::new(0);
    let mut x = relay_core::entorno::epoch_now_millis().unsigned_abs()
        ^ (u64::from(std::process::id()) << 32)
        ^ CONTADOR.fetch_add(1, Ordering::Relaxed);
    // splitmix64: spreads the three sources over all 128 bits.
    let mut siguiente = || {
        x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = x;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    let (a, b) = (siguiente(), siguiente());
    let hex: String = format!("{a:016x}{b:016x}").chars().take(32).collect();
    format!(
        "{}-{}-4{}-a{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[13..16],
        &hex[17..20],
        &hex[20..32]
    )
}

/// File name of the guard hook inside grok's hooks directory.
pub const ARCHIVO_GUARD_GROK: &str = "agent-relay.json";

/// grok's hooks directory: `$GROK_HOME/hooks`, else `~/.grok/hooks`.
#[must_use]
pub fn dir_hooks_grok() -> Option<PathBuf> {
    std::env::var_os("GROK_HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .or_else(|| relay_core::fs::home_dir().map(|h| h.join(".grok")))
        .map(|h| h.join("hooks"))
}

/// Writes the `PreToolUse` guard and the `Stop` inactivity edge into grok's
/// hooks directory, only when its content changed. grok loads hooks from
/// files alone: the `GROK_CONFIG` overlay drops them (GROK-ENSAYO,
/// 2026-12-17). The file is global, so `hook.js` acts only inside a relay
/// session and leaves the rest alone.
pub fn instalar_guard_grok(dir: &Path, hook: &str) -> Result<(), String> {
    let gancho = json!({"type": "command", "command": hook});
    // ESTADO-POR-HOOKS: `$PPID` of the hook's shell is the grok process;
    // the Stop entry hands it to the adapter, which reports it with the edge.
    let parada = json!({
        "type": "command",
        "command": format!("AGENT_RELAY_HOOK_PID=$PPID {hook}"),
    });
    let ajustes = json!({
        "hooks": {
            "PreToolUse": [{"matcher": MATCHER_GROK, "hooks": [gancho]}],
            // DESPERTAR-EN-BORDE: `Stop` is grok's inactivity edge; the same
            // entry answers it by calling `relay borde --estado idle`.
            "Stop": [{"hooks": [parada]}],
        },
    });
    let texto = format!("{ajustes}\n");
    let ruta = dir.join(ARCHIVO_GUARD_GROK);
    if std::fs::read_to_string(&ruta).is_ok_and(|v| v == texto) {
        return Ok(());
    }
    let falla = |e: std::io::Error| format!("guard de grok en {}: {e}", ruta.display());
    relay_core::fs::write_atomic(&ruta, texto).map_err(falla)
}

/// The argv (without the prompt) starting the grok dev: headless `-p`
/// (the launcher appends the prompt), a fixed session id, JSON output, the
/// always-approve permission mode, the project model and the worktree cwd.
/// `AGENT_RELAY_BUZON` goes in front of the binary so grok and its hooks see
/// the mailbox; the guard itself is a file hook ([`instalar_guard_grok`]).
pub fn comando_grok(
    binario: &str,
    sesion: &str,
    buzon: &str,
    modelo: Option<&str>,
    directorio: Option<&str>,
) -> Vec<String> {
    let mut cmd = [
        "env".to_string(),
        format!("AGENT_RELAY_BUZON={buzon}"),
        binario.to_string(),
        "--session-id".to_string(),
        sesion.to_string(),
        "--output-format".to_string(),
        "json".to_string(),
        "--permission-mode".to_string(),
        PERMISO_GROK.to_string(),
    ]
    .to_vec();
    if let Some(m) = modelo.filter(|m| !m.is_empty()) {
        cmd.extend(["-m".to_string(), m.to_string()]);
    }
    if let Some(d) = directorio.filter(|d| !d.is_empty()) {
        cmd.extend(["--cwd".to_string(), d.to_string()]);
    }
    // `-p` last: arrancar appends the prompt as the next argument.
    cmd.push("-p".to_string());
    cmd
}

impl Lanzar for CliHarness {
    fn comando_minimo(&self, a: &Arranque) -> Result<Vec<String>, String> {
        match self.sabor {
            Sabor::Claude => Ok(comando_claude_una_respuesta(&self.binario, a.modelo)),
            _ => self.comando(a),
        }
    }

    fn comando(&self, a: &Arranque) -> Result<Vec<String>, String> {
        match self.sabor {
            Sabor::Claude => Ok(comando_claude(
                &self.binario,
                a.titulo,
                a.buzon,
                a.modelo,
                &self.hook(),
                &hook_claude_reporte(self.hook_js.as_deref().unwrap_or(Path::new(""))),
            )),
            Sabor::Codex => Ok(comando_codex(&self.binario, a.modelo)),
            Sabor::Grok => {
                let dir = self
                    .hooks_grok
                    .clone()
                    .or_else(dir_hooks_grok)
                    .ok_or("sin HOME para el guard de grok")?;
                instalar_guard_grok(&dir, &self.hook())?;
                Ok(comando_grok(
                    &self.binario,
                    &uuid_sesion(),
                    a.buzon,
                    a.modelo,
                    a.directorio,
                ))
            }
        }
    }

    fn sesion_de_linea(&self, linea: &str) -> Option<String> {
        match self.sabor {
            Sabor::Claude => self
                .agente
                .as_ref()
                .and_then(|agente| sesion_claude(linea, agente)),
            Sabor::Codex => sesion_hilo(linea),
            Sabor::Grok => sesion_json(linea),
        }
    }

    /// grok gets `--session-id <uuid>` at launch and prints its JSON only
    /// when the turn ends, so the id comes from the argv.
    fn sesion_del_comando(&self, cmd: &[String]) -> Option<String> {
        if self.sabor != Sabor::Grok {
            return None;
        }
        cmd.windows(2)
            .find(|par| par[0] == "--session-id")
            .map(|par| par[1].clone())
    }

    /// codex and grok name their quota in the output (`usage limit`; grok:
    /// «You've hit your usage limit», GROK-ENSAYO); claude has no quota probe
    /// in the Python harness, so it never reports one.
    fn cuota_agotada(&self, salida: &str) -> bool {
        matches!(self.sabor, Sabor::Codex | Sabor::Grok)
            && salida.to_lowercase().contains("usage limit")
    }

    /// Why no usable session came out (LANZAMIENTO-SIN-DEV): each CLI names
    /// its own service failure in its own words; the shared markers plus the
    /// per-sabor ones decide here, and the nucleus only sees the cause.
    fn causa(&self, falla: &crate::arrancar::SinSesion) -> relay_core::evento::CausaCaida {
        let marcas: &[&str] = match self.sabor {
            Sabor::Claude => &["daemon", "api error: 5"],
            Sabor::Codex => &["stream error", "502"],
            Sabor::Grok => &["model_not_found", "503"],
        };
        crate::arrancar::causa_de_lanzamiento(falla, marcas)
    }
}

impl Harness for CliHarness {
    fn encontrar_sesion(&self, buzon: &str) -> Option<String> {
        self.sesiones.encontrar_sesion(buzon)
    }

    fn ocupada(&self, sesion: &str) -> bool {
        self.sesiones.ocupada(sesion)
    }

    fn despertable(&self, sesion: &str) -> bool {
        self.sesiones.despertable(sesion)
    }

    fn entregar(&mut self, sesion: &str, aviso: &str) -> bool {
        self.sesiones.entregar(sesion, aviso)
    }

    fn compacto_desde(&self, sesion: &str, ts: f64) -> Option<bool> {
        self.sesiones.compacto_desde(sesion, ts)
    }

    fn sesion_fallida(&self, sesion: &str) -> Option<String> {
        self.sesiones.sesion_fallida(sesion)
    }

    /// Claude stops with `claude stop <short id>`: the short id is the first
    /// eight characters of the session id the receipt keeps. The stop is a
    /// request, not proof: `claude agents --json` must no longer list the
    /// session. Codex and grok expose no session interrupt: they stop the dev
    /// process the receipt recorded, when it has one.
    fn detener(&self, sesion: &str) -> Detencion {
        if self.sabor != Sabor::Claude {
            return match self.proceso {
                Some((pid, inicio)) => relay_core::proceso::terminar_identidad(pid, inicio),
                None => Detencion::SinPrueba(
                    "este harness no expone una señal de parada y el recibo no trae el pid \
                     del dev; verifica el proceso a mano y descarta el pedido sin --detener"
                        .to_string(),
                ),
            };
        }
        let corto: String = sesion.chars().take(8).collect();
        if corto.is_empty() {
            return Detencion::SinPrueba("sin sesion que detener".to_string());
        }
        let out = match std::process::Command::new(&self.binario)
            .args(["stop", &corto])
            .stdin(std::process::Stdio::null())
            .output()
        {
            Ok(out) => out,
            Err(e) => {
                return Detencion::SinPrueba(format!("{} stop {corto}: {e}", self.binario));
            }
        };
        if !out.status.success() {
            return Detencion::SinPrueba(format!(
                "{} stop {corto}: {}",
                self.binario,
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        match agentes(&self.binario) {
            Some(ids) if ids.iter().any(|id| id == sesion || id.starts_with(&corto)) => {
                Detencion::SinPrueba(format!(
                    "la sesión {corto} sigue en `{} agents --json` tras stop; repite",
                    self.binario
                ))
            }
            Some(_) => Detencion::Probada(Fuente::Ausente),
            None => Detencion::SinPrueba(format!(
                "no se pudo verificar la ausencia de {corto}: `{} agents --json` no respondió",
                self.binario
            )),
        }
    }
}

/// Short and full session ids `claude agents --json` reports; `None` when
/// the binary cannot be run or its answer is not the expected list.
fn agentes(binario: &str) -> Option<Vec<String>> {
    let out = std::process::Command::new(binario)
        .args(["agents", "--json"])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    let lista: Value = serde_json::from_slice(&out.stdout).ok()?;
    let mut ids = Vec::new();
    for agente in lista.as_array()? {
        for clave in ["id", "sessionId"] {
            if let Some(id) = agente.get(clave).and_then(Value::as_str) {
                ids.push(id.to_string());
            }
        }
    }
    Some(ids)
}
