//! The red without the fix at `registrar-pr` (RUST-66 B): ports
//! `red.sin_rojo_vigente`, `boundary.ok_dueno` and the `_rojo_sin_fix`
//! call, which now runs `relay_gate::red` in process.

use relay_git::arbol::Git;
use serde_json::Value;
use std::path::Path;

fn palabra(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `\bOK\s+del\s+dueño\b` (case-insensitive) at char index `i` of `t`.
fn ok_en(t: &[char], i: usize) -> bool {
    if i > 0 && palabra(t[i - 1]) {
        return false;
    }
    let mut k = i;
    for (n, w) in ["ok", "del", "dueño"].iter().enumerate() {
        if n > 0 {
            let desde = k;
            while k < t.len() && t[k].is_whitespace() {
                k += 1;
            }
            if k == desde {
                return false;
            }
        }
        for wc in w.chars() {
            if t.get(k).is_none_or(|c| c.to_lowercase().next() != Some(wc)) {
                return false;
            }
            k += 1;
        }
    }
    t.get(k).is_none_or(|c| !palabra(*c))
}

/// `\bM-\d+\b` (case-insensitive) at char index `i` of `t`.
fn cita_en(t: &[char], i: usize) -> bool {
    if (i > 0 && palabra(t[i - 1])) || !matches!(t[i], 'm' | 'M') || t.get(i + 1) != Some(&'-') {
        return false;
    }
    let mut k = i + 2;
    while t.get(k).is_some_and(char::is_ascii_digit) {
        k += 1;
    }
    k > i + 2 && t.get(k).is_none_or(|c| !palabra(*c))
}

/// The reason cites the owner explicitly (`OK del dueño M-NNN`).
pub fn ok_dueno(motivo: &str) -> bool {
    let t: Vec<char> = motivo.chars().collect();
    (0..t.len()).any(|i| ok_en(&t, i)) && (0..t.len()).any(|i| cita_en(&t, i))
}

/// The owner's `sin_rojo` a relocated delivery inherits, if it still holds:
/// the last registration was that exception and both heads merge into the
/// same tree with the current main. Fail-closed.
pub fn sin_rojo_vigente(
    git: &dyn Git,
    project: &Path,
    data: &Value,
    main: &str,
    head: &str,
) -> Option<String> {
    let motivo = data.get("sin_rojo").and_then(Value::as_str)?.trim();
    if motivo.is_empty() || motivo == relay_rules::red::SOLO_TESTS || !ok_dueno(motivo) {
        return None;
    }
    let pr_head = data
        .get("pr_head")
        .and_then(Value::as_str)
        .filter(|h| !h.is_empty())?;
    let rojo_head = data
        .get("rojo")
        .and_then(|r| r.get("head"))
        .and_then(Value::as_str);
    if rojo_head == Some(pr_head) {
        return None;
    }
    relay_git::fusion::misma_fusion(git, project, pr_head, head, Some(main))
        .then(|| motivo.to_string())
}

/// What `_rojo_sin_fix` needs besides git.
pub struct Rojo<'a> {
    /// Application checkout.
    pub project: &'a Path,
    /// Management root.
    pub gestion: &'a Path,
    /// The agent-relay checkout (the tool).
    pub tool: &'a Path,
    /// Base and head of the PR.
    pub base: &'a str,
    /// PR head.
    pub head: &'a str,
    /// Ticket of the request.
    pub ticket: Option<&'a str>,
    /// PR number.
    pub pr: u64,
    /// The owner's exception, if any.
    pub sin_rojo: Option<&'a str>,
}

/// `None` when a PR test detects the change, else the exception.
pub fn rojo_sin_fix(r: &Rojo, git: &dyn Git) -> Result<Option<String>, String> {
    let config = relay_config::proyecto::leer(r.project).map_err(|e| e.to_string())?;
    let state =
        relay_gate::tree::State::from_config(config.estado.as_ref()).map_err(|e| e.to_string())?;
    let req = relay_gate::red::Request {
        project: r.project.to_path_buf(),
        gestion: r.gestion.to_path_buf(),
        tool: r.tool.to_path_buf(),
        base: r.base.to_string(),
        head: r.head.to_string(),
        ticket: r.ticket.map(str::to_string),
        pr: i64::try_from(r.pr).ok(),
        exception: r.sin_rojo.map(str::to_string),
        command: config.rojo.clone(),
        renounced: config.gate_sin.contains_key("rojo"),
        tests_glob: config.tests_glob.clone(),
        junit: config.junit.clone(),
        known_failures: config.fallos_conocidos.clone(),
        state,
        timeout_s: config.topes.gate_tope_s,
        test_max_s: config.topes.pt_test_max_s,
        failures_max: config.topes.pt_fallos_max,
    };
    relay_gate::red::red(&req, git).map_err(|e| match e {
        relay_gate::Error::Payload(m) => m,
        e => e.to_string(),
    })
}
