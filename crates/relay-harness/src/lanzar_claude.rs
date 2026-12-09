//! The claude adapter of [`Lanzar`] (RUST-91A-LANZADOR): ports
//! `adapters/claude/harness.py::lanzar` and `_session_id`.

use std::path::PathBuf;

use serde_json::{json, Value};

use crate::lanzar_opencode::{Arranque, Lanzar};

/// Tools the guard hook watches (`_MATCHER`).
const MATCHER: &str = "Edit|Write|MultiEdit|Bash";

/// Resolves a short agent id to its full session id.
pub type BuscarAgente = Box<dyn Fn(&str) -> Option<String>>;

/// `claude --bg` launcher with the shared guard as a `PreToolUse` hook.
pub struct LanzarClaude {
    /// `adapters/claude/hook.js` of the installed skill.
    pub hook_js: PathBuf,
    /// Full session id of a `claude logs <short id>` (from `claude agents --json`).
    pub agente: BuscarAgente,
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

impl LanzarClaude {
    fn hook(&self) -> String {
        let uri = format!("file://{}", self.hook_js.display());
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
}

impl Lanzar for LanzarClaude {
    fn comando(&self, a: &Arranque) -> Result<Vec<String>, String> {
        let hook = json!({"type": "command", "command": self.hook()});
        let ajustes = json!({
            "env": {"AGENT_RELAY_BUZON": a.buzon},
            "hooks": {"PreToolUse": [{"matcher": MATCHER, "hooks": [hook]}]},
        });
        let mut cmd = [a.binario, "--bg", "-n", a.titulo, "--settings"]
            .map(str::to_string)
            .to_vec();
        cmd.push(ajustes.to_string());
        if let Some(m) = a.modelo.filter(|m| !m.is_empty()) {
            cmd.extend(["--model".to_string(), m.to_string()]);
        }
        Ok(cmd)
    }

    /// `claude --bg` prints `claude logs <short id>`, not JSON: the short id
    /// resolves through [`LanzarClaude::agente`].
    fn sesion_de_linea(&self, linea: &str) -> Option<String> {
        sesion_json(linea).or_else(|| {
            let corto = linea
                .split("claude logs ")
                .nth(1)?
                .split_whitespace()
                .next()?;
            (self.agente)(corto)
        })
    }
}

impl LanzarClaude {
    /// The real adapter: the skill's hook and `claude agents --json` to
    /// turn the short id into the session id.
    #[must_use]
    pub fn real(skill: &std::path::Path, binario: &str) -> Self {
        let binario = binario.to_string();
        Self {
            hook_js: skill.join("adapters/claude/hook.js"),
            agente: Box::new(move |corto: &str| {
                let out = std::process::Command::new(&binario)
                    .args(["agents", "--json"])
                    .stdin(std::process::Stdio::null())
                    .output()
                    .ok()?;
                let agentes: Value = serde_json::from_slice(&out.stdout).ok()?;
                agentes.as_array()?.iter().find_map(|a| {
                    (a.get("id")?.as_str()? == corto)
                        .then(|| a.get("sessionId")?.as_str().map(str::to_string))
                        .flatten()
                })
            }),
        }
    }
}
