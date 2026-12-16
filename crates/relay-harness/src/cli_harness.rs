//! One CLI harness for the claude and codex adapters (RUST-91C-CLAUDE-CODEX).
//!
//! Ports the launch paths of `adapters/claude/{harness,wake}.py` and
//! `adapters/codex/{harness,wake}.py`: a single [`CliHarness`] parametrized
//! by binary and flags, with one instance per adapter ([`CliHarness::claude`]
//! and [`CliHarness::codex`]). The hooks stay in JS; only argv shapes port.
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
//! - waking only builds the argv ([`CliHarness::comando_aviso`]); running it
//!   and reading the store live with the launcher, not the adapter.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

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

/// Resolves a short agent id to its full session id.
pub type BuscarAgente = Box<dyn Fn(&str) -> Option<String>>;

/// One parametrized CLI harness: binary plus flags, one instance per adapter.
pub struct CliHarness {
    sabor: Sabor,
    binario: String,
    hook_js: Option<PathBuf>,
    agente: Option<BuscarAgente>,
    sesiones: Ficticio,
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
        }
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

    /// The wake argv: what the Python `wake._entregar_aviso` ran.
    ///
    /// The prompt goes before the flags: otherwise the flag swallows the
    /// prompt and the resume fails (DEV-CLAUDE-SID).
    #[must_use]
    pub fn comando_aviso(&self, aviso: &str, sesion: &str, modelo: Option<&str>) -> Vec<String> {
        match self.sabor {
            Sabor::Claude => [
                self.binario.clone(),
                "-p".to_string(),
                aviso.to_string(),
                "--resume".to_string(),
                sesion.to_string(),
                "--output-format".to_string(),
                "json".to_string(),
            ]
            .to_vec(),
            Sabor::Codex => {
                let mut cmd = [
                    self.binario.clone(),
                    "exec".to_string(),
                    "resume".to_string(),
                    sesion.to_string(),
                    aviso.to_string(),
                ]
                .to_vec();
                cmd.extend(SANDBOX_CODEX.iter().map(|f| (*f).to_string()));
                cmd.extend([
                    "-m".to_string(),
                    modelo
                        .filter(|m| !m.is_empty())
                        .unwrap_or(MODELO_CODEX)
                        .to_string(),
                ]);
                cmd
            }
        }
    }

    /// The `node` command running the adapter hook entry on stdin payload.
    fn hook(&self) -> String {
        hook_claude(self.hook_js.as_deref().unwrap_or(Path::new("")))
    }
}

/// The `node` command running the claude adapter hook entry on stdin payload.
#[must_use]
pub fn hook_claude(hook_js: &Path) -> String {
    let uri = format!("file://{}", hook_js.display());
    let js = format!(
        "// guard-puerto (reglas compartidas): enforceStatusSoloStatuspy sobre \
         eventoDesdeClaude / hookClaudeGuard (shell_guard.js)\n\
         const g = await import({}); g.default.guard();",
        json!(uri)
    );
    format!(
        "node --input-type=module -e '{}'",
        js.replace('\'', r"'\''")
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

/// The argv (without the prompt) starting the claude dev titled `titulo`.
pub fn comando_claude(
    binario: &str,
    titulo: &str,
    buzon: &str,
    modelo: Option<&str>,
    hook: &str,
) -> Vec<String> {
    let gancho = json!({"type": "command", "command": hook});
    let ajustes = json!({
        "env": {"AGENT_RELAY_BUZON": buzon},
        "hooks": {"PreToolUse": [{"matcher": MATCHER_CLAUDE, "hooks": [gancho]}]},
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

impl Lanzar for CliHarness {
    fn comando(&self, a: &Arranque) -> Result<Vec<String>, String> {
        match self.sabor {
            Sabor::Claude => Ok(comando_claude(
                &self.binario,
                a.titulo,
                a.buzon,
                a.modelo,
                &self.hook(),
            )),
            Sabor::Codex => Ok(comando_codex(&self.binario, a.modelo)),
        }
    }

    fn sesion_de_linea(&self, linea: &str) -> Option<String> {
        match self.sabor {
            Sabor::Claude => self
                .agente
                .as_ref()
                .and_then(|agente| sesion_claude(linea, agente)),
            Sabor::Codex => sesion_hilo(linea),
        }
    }

    /// Only codex names its quota in the output (`usage limit`); claude has
    /// no quota probe in the Python harness, so it never reports one.
    fn cuota_agotada(&self, salida: &str) -> bool {
        self.sabor == Sabor::Codex && salida.to_lowercase().contains("usage limit")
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
    /// eight characters of the session id the receipt keeps. Codex has no
    /// interrupt and keeps the trait default.
    fn detener(&self, sesion: &str) -> Result<(), String> {
        if self.sabor != Sabor::Claude {
            return Err("el harness no soporta interrumpir".to_string());
        }
        let corto: String = sesion.chars().take(8).collect();
        if corto.is_empty() {
            return Err("sin sesion que detener".to_string());
        }
        let out = std::process::Command::new(&self.binario)
            .args(["stop", &corto])
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("{} stop {corto}: {e}", self.binario))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "{} stop {corto}: {}",
                self.binario,
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    }
}
