//! Gate verdict as a type, not text (family C).
//!
//! The 13 historical `result` values map exactly once. A red without
//! attribution is not guessed: it becomes `NoVerdict`. `Origin` is separate:
//! `cache` and `ok-incremental` describe where the outcome came from, not the
//! outcome itself.

use relay_core::ids::ArbolId;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

use crate::Error;

/// Where a red comes from: head, base or both (gate invariant).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Attribution {
    Head,
    Base,
    Both,
}

impl Attribution {
    /// Stable name in the book and the Python bridge.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Head => "Head",
            Self::Base => "Base",
            Self::Both => "Both",
        }
    }
}

impl FromStr for Attribution {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "Head" | "head" => Ok(Self::Head),
            "Base" | "base" => Ok(Self::Base),
            "Both" | "both" | "Ambos" | "ambos" => Ok(Self::Both),
            other => Err(Error::Payload(format!("unknown attribution: {other}"))),
        }
    }
}

/// Is this a green row? Single green predicate (runner `verde`).
///
/// `cruza` is the inherited-red overlap computed by `red` in Python;
/// `tiene_tests`/`tests_nulo` mirror `"tests" in fila and fila["tests"] is None`.
#[must_use]
pub fn es_verde(
    resultado: &str,
    sha: Option<&str>,
    sin: &[String],
    modo: Option<&str>,
    tiene_tests: bool,
    tests_nulo: bool,
    cruza: bool,
) -> bool {
    (resultado == "ok" || resultado == "ok-incremental")
        && sha.is_some_and(|s| !s.is_empty())
        && !(sin.iter().all(|s| s != "resultados")
            && modo.unwrap_or("completa") == "completa"
            && tiene_tests
            && tests_nulo)
        && !cruza
}

/// Single verdict point by count, complete and incremental.
///
/// Red even when the command exited 0 if the main run carries failures
/// or errors. Nested-fixture `FAILED`s never count (the main count rules).
#[must_use]
pub fn cuenta_con_fallos(fallidos: usize, errores: usize) -> bool {
    fallidos > 0 || errores > 0
}

/// The phase that stopped the gate, from the runner's `[fase-roja]` marker.
#[must_use]
pub fn fase_roja(salida: &str) -> Option<&str> {
    salida
        .lines()
        .rev()
        .find_map(|l| l.strip_prefix("[fase-roja] "))
        .map(str::trim)
}

/// Rejection detail: at most three failing tests (bounded cost); with no
/// failing test, the phase that stopped the gate (GATE-FASE-ROJA).
#[must_use]
pub fn detalle_rechazo(
    codigo: i32,
    fallos: &[String],
    incremental: bool,
    fase: Option<&str>,
) -> String {
    let nombre = if incremental {
        "gate incremental rechazado"
    } else {
        "gate rechazado"
    };
    let detalle = format!("{nombre} ({codigo}); se conserva el worktree");
    if fallos.is_empty() {
        match fase {
            Some(f) => format!("{detalle}; fase roja: {f}"),
            None => detalle,
        }
    } else {
        format!(
            "{detalle}; tests fallidos: {}",
            fallos
                .iter()
                .take(3)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

/// Prefix of the motive of a machine-dependent red: every failed test fails
/// in the gate run and passes alone on the same tree. The row stays green
/// (`ok` / `ok-incremental`): it is not a regression of the PR, but the
/// notice names the tests. There is no dedicated `resultado` value on
/// purpose: every existing reader (`es_verde`, `es_rojo`, `rojo_real`,
/// the harvest) judges the row by its green result, so the delivery is not
/// returned and `registrar` / `mergear` accept it.
pub const ENVIRONMENT_DEPENDENT: &str = "environment-dependent";

/// Row `motivo` of an environment-dependent run: the mark plus the tests.
#[must_use]
pub fn environment_motive(tests: &[String]) -> String {
    if tests.is_empty() {
        return ENVIRONMENT_DEPENDENT.to_string();
    }
    format!("{ENVIRONMENT_DEPENDENT}: {}", tests.join(", "))
}

/// A failed test id; validated at birth.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TestId(String);

impl TestId {
    /// Build validating (empty or control chars fail).
    pub fn new(value: impl Into<String>) -> Result<Self, Error> {
        let text = value.into();
        if text.trim().is_empty() || text.chars().any(char::is_control) {
            return Err(Error::Payload("empty test id or with controls".to_string()));
        }
        Ok(Self(text))
    }

    /// Borrowed view of the name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Where the outcome came from. Not a verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Origin {
    /// Full gate run.
    Run,
    /// Outcome reused from another tree.
    Cache { from: ArbolId },
    /// Incremental run over a test selection.
    Incremental { selection: String },
}

/// Three real verdicts. `Red` requires attribution and tests by construction.
///
/// ```compile_fail
/// use relay_gate::verdict::Verdict;
/// // A red without attribution does not compile: no reader has to guess it.
/// let _ = Verdict::Red { tests: vec![] };
/// ```
///
/// ```compile_fail
/// use relay_gate::verdict::Verdict;
/// let _ = Verdict::NoVerdict {};
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Verdict {
    Green,
    Red {
        attribution: Attribution,
        tests: Vec<TestId>,
    },
    NoVerdict {
        cause: String,
    },
}

const RED: &[&str] = &[
    "rojo",
    "tope",
    "excepcion",
    "vacia",
    "carga",
    "error",
    "rechazo",
    "reemplazado",
];

/// Is this a red value of the catalog? (mechanical refusals only fire on reds).
#[must_use]
pub fn es_rojo(result: &str) -> bool {
    RED.contains(&result)
}

/// Inverse projection for the gate event row: always one of the 13 values.
#[must_use]
pub const fn to_result(verdict: &Verdict) -> &'static str {
    match verdict {
        Verdict::Green => "verde",
        Verdict::Red { .. } => "rojo",
        Verdict::NoVerdict { .. } => "error",
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_environment_motive_names_the_tests_on_a_green_result() {
        assert!(es_verde(
            "ok-incremental",
            Some("abc"),
            &[],
            Some("incremental"),
            true,
            false,
            false
        ));
        assert!(es_verde(
            "ok",
            Some("abc"),
            &[],
            Some("completa"),
            true,
            false,
            false
        ));
        assert!(!es_rojo("ok-incremental"));
        assert!(!es_rojo("ok"));
    }

    #[test]
    fn the_environment_motive_names_the_tests() {
        assert_eq!(
            environment_motive(&["m > a".to_string(), "m > b".to_string()]),
            "environment-dependent: m > a, m > b"
        );
        assert_eq!(environment_motive(&[]), "environment-dependent");
    }
}
