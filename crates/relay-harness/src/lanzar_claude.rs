//! The claude adapter of [`Lanzar`] (RUST-91A-LANZADOR): ports
//! `adapters/claude/harness.py::lanzar` and `_session_id`.
//!
//! The argv shapes live in [`crate::cli_harness`] (one home, no twins);
//! this module keeps the adapter surface (`LanzarClaude::real`, used by the
//! engine launcher) delegating there.

use std::path::PathBuf;

use serde_json::Value;

use crate::cli_harness::{
    comando_claude, comando_claude_una_respuesta, hook_claude, hook_claude_reporte, sesion_claude,
    BuscarAgente,
};
use crate::lanzar_opencode::{Arranque, Lanzar};

/// The session id of a JSON line under any of the CLI's three spellings.
/// Single home: [`crate::cli_harness::sesion_json`]; re-exported so the
/// adapter path keeps working.
pub use crate::cli_harness::sesion_json;
pub use crate::cli_harness::MATCHER_CLAUDE as MATCHER;

/// `claude --bg` launcher with the shared guard as a `PreToolUse` hook.
pub struct LanzarClaude {
    /// `adapters/claude/hook.js` of the installed skill.
    pub hook_js: PathBuf,
    /// Full session id of a `claude logs <short id>` (from `claude agents --json`).
    pub agente: BuscarAgente,
}

impl LanzarClaude {
    fn hook(&self) -> String {
        hook_claude(&self.hook_js)
    }
}

impl Lanzar for LanzarClaude {
    /// One foreground call (`-p`): answers once and exits, unlike the
    /// `--bg` launch [`Lanzar::comando`] builds.
    fn comando_minimo(&self, a: &Arranque) -> Result<Vec<String>, String> {
        Ok(comando_claude_una_respuesta(a.binario, a.modelo))
    }

    fn comando(&self, a: &Arranque) -> Result<Vec<String>, String> {
        Ok(comando_claude(
            a.binario,
            a.titulo,
            a.buzon,
            a.modelo,
            &self.hook(),
            &hook_claude_reporte(&self.hook_js),
        ))
    }

    /// `claude --bg` prints `claude logs <short id>`, not JSON: the short id
    /// resolves through [`LanzarClaude::agente`].
    fn sesion_de_linea(&self, linea: &str) -> Option<String> {
        sesion_claude(linea, &self.agente)
    }

    /// The claude daemon down is a service failure, not a dev one
    /// (LANZAMIENTO-SIN-DEV): the engine waits and retries instead of
    /// burning the attempt.
    fn causa(&self, falla: &crate::arrancar::SinSesion) -> relay_core::evento::CausaCaida {
        crate::arrancar::causa_de_lanzamiento(falla, &["daemon"])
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
