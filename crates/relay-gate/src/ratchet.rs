//! Known-failures ratchet for a red trunk (RUST-DIST-AWAY).
//!
//! Ports `scripts/gate/ratchet.py`: `list` lets the known-failures list only
//! shrink, `suite` rejects a new failure, a failure that no longer fails, or
//! a run that never reached its summary. The log defaults parse `node --test`
//! output (`--fail-re`/`--summary-re` override them for another runner);
//! `--junit` reads the failures from a JUnit report instead, runner-agnostic.
//! File reads stay here so the CLI (`relay trinquete`) is a thin printer.

use std::collections::BTreeSet;
use std::path::Path;

/// Default failure pattern: `node --test` output (`✖ name (3.4ms)`).
pub const NODE_FAIL: &str = r"^\s*✖ (.*?)(?: \([0-9.]+m?s\))?$";

/// Default summary pattern: `node --test` output (`ℹ tests N`).
pub const NODE_SUMMARY: &str = r"ℹ tests [0-9]+";

/// ANSI color codes: a runner with `FORCE_COLOR` interleaves them and would
/// break the failure/summary patterns.
const ANSI: &str = r"\x1b\[[0-9;?]*[ -/]*[@-~]";

/// Test names of a known-failures list: one per line, `#` comments ignored.
#[must_use]
pub fn known(text: &str) -> BTreeSet<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// [`known`] over a file; a missing list is empty, like the Python reader.
pub fn leer_conocidos(ruta: &Path) -> Result<BTreeSet<String>, String> {
    match std::fs::read_to_string(ruta) {
        Ok(texto) => Ok(known(&texto)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeSet::new()),
        Err(e) => Err(format!("cannot read {}: {e}", ruta.display())),
    }
}

/// Failure names of a log: the first group of each `fail_re` line match.
///
/// `failing tests:` never names a test, like in the Python reader.
pub fn failing(log: &str, fail_re: &str) -> Result<BTreeSet<String>, String> {
    let patron =
        regex::Regex::new(&format!("^(?:{fail_re})")).map_err(|e| format!("bad --fail-re: {e}"))?;
    let mut nombres = BTreeSet::new();
    for linea in log.lines() {
        let Some(cap) = patron.captures(linea) else {
            continue;
        };
        let Some(nombre) = cap.get(1).map(|m| m.as_str()) else {
            return Err(format!("--fail-re names no test (no group 1): {fail_re}"));
        };
        if nombre != "failing tests:" {
            nombres.insert(nombre.to_string());
        }
    }
    Ok(nombres)
}

/// The log with ANSI color codes stripped.
#[must_use]
pub fn sin_ansi(log: &str) -> String {
    regex::Regex::new(ANSI)
        .map(|patron| patron.replace_all(log, "").into_owned())
        .unwrap_or_else(|_| log.to_string())
}

/// Whether the log reached its summary (`re.search` semantics).
pub fn summary_seen(log: &str, summary_re: &str) -> Result<bool, String> {
    let patron = regex::Regex::new(&format!("(?m)(?:{summary_re})"))
        .map_err(|e| format!("bad --summary-re: {e}"))?;
    Ok(patron.is_match(log))
}

/// Read a log file the way the suite check needs it (lossy, like `errors="replace"`).
pub fn leer_log_o_error(ruta: &Path) -> Result<String, String> {
    match std::fs::read(ruta) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) => Err(format!("cannot read {}: {e}", ruta.display())),
    }
}

/// `list`: the known-failures list can only shrink. `Err` carries what
/// the commit under test adds over its parent.
pub fn check_list(actual: &BTreeSet<String>, padre: &BTreeSet<String>) -> Result<(), Vec<String>> {
    let alta: Vec<String> = actual.difference(padre).cloned().collect();
    if alta.is_empty() {
        Ok(())
    } else {
        Err(alta)
    }
}

/// `suite` over failure names: no new failure, none fixed without removal.
/// `Err` carries the rejection message and the offending names, sorted.
pub fn check_suite(
    fallos: &BTreeSet<String>,
    conocidos: &BTreeSet<String>,
) -> Result<(), (String, Vec<String>)> {
    let nuevos: Vec<String> = fallos.difference(conocidos).cloned().collect();
    if !nuevos.is_empty() {
        return Err((
            "new failures, not in the known-failures list:".to_string(),
            nuevos,
        ));
    }
    let fijos: Vec<String> = conocidos.difference(fallos).cloned().collect();
    if !fijos.is_empty() {
        return Err((
            "no longer failing; remove them from the list in this same commit:".to_string(),
            fijos,
        ));
    }
    Ok(())
}

/// `suite` over a log: summary first, then [`check_suite`].
/// `Err` carries the rejection message and the offending lines or names.
pub fn suite_log(
    log: &str,
    conocidos: &BTreeSet<String>,
    fail_re: &str,
    summary_re: &str,
) -> Result<(), (String, Vec<String>)> {
    let limpio = sin_ansi(log);
    if !summary_seen(&limpio, summary_re).map_err(|e| (e, Vec::new()))? {
        let ultimas: Vec<String> = limpio
            .lines()
            .rev()
            .take(5)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(str::to_string)
            .collect();
        return Err((
            "the suite never reached its summary; rejected. Last lines:".to_string(),
            ultimas,
        ));
    }
    let fallos = failing(&limpio, fail_re).map_err(|e| (e, Vec::new()))?;
    check_suite(&fallos, conocidos)
}

/// `suite --junit`: failure names of a JUnit report.
/// `Err` carries the rejection message, like a log without summary.
pub fn fallos_junit(ruta: &Path) -> Result<BTreeSet<String>, (String, Vec<String>)> {
    let conocidos = BTreeSet::new();
    let (resumen, aviso, _) = crate::junit::parse_file(ruta, 0.0, &conocidos).map_err(|e| {
        (
            format!("the suite never reached its summary; {e}"),
            Vec::new(),
        )
    })?;
    match resumen {
        None => Err((
            format!(
                "the suite never reached its summary; {}",
                aviso.unwrap_or_default()
            ),
            Vec::new(),
        )),
        Some(resumen) => Ok(resumen.nombres.into_iter().collect()),
    }
}
