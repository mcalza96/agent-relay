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

/// Attribute a red from which tree failed (never guessed).
///
/// Both red is `Both`; a run that never compared stays `Head` by
/// construction of the bounded run, never by guessing the base.
#[must_use]
pub const fn attribute(base_red: bool, head_red: bool) -> Attribution {
    match (base_red, head_red) {
        (true, true) => Attribution::Both,
        (true, false) => Attribution::Base,
        (false, true) => Attribution::Head,
        (false, false) => Attribution::Head,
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

/// Mark of a machine-dependent red: every failed test fails in the gate
/// run and passes alone on the same tree. The delivery is not returned
/// for it, but the notice names the tests.
///
/// The row `resultado` carries this same value. It is neither green nor
/// one of the 13 historical reds on purpose: the green judges
/// ([`es_verde`]) and the red ones ([`es_rojo`], `rojo_real`) miss it by
/// exact match, so every existing reader fails closed (no green cache,
/// no red harvest, no attribution) until one learns the mark.
pub const ENVIRONMENT_DEPENDENT: &str = "environment-dependent";

/// Is this the environment-dependent row result (never guessed)?
#[must_use]
pub fn is_environment_result(result: &str) -> bool {
    result == ENVIRONMENT_DEPENDENT
}

/// Row `motivo` of an environment-dependent run: the mark plus the tests.
#[must_use]
pub fn environment_motive(tests: &[String]) -> String {
    if tests.is_empty() {
        return ENVIRONMENT_DEPENDENT.to_string();
    }
    format!("{ENVIRONMENT_DEPENDENT}: {}", tests.join(", "))
}

/// Does the load message quote an id the PR adds?
///
/// A load error is legitimate only when it names something the diff adds
/// (a new file or a new production identifier, never a test-only add).
/// Words split on anything that is not alphanumeric or `_`.
#[must_use]
pub fn legitimate_load(message: &str, added: &[String]) -> bool {
    let words: Vec<&str> = message
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|s| !s.is_empty())
        .collect();
    added.iter().any(|name| words.contains(&name.as_str()))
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

/// Data the book brings when mapping a historical row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Context {
    /// Gated tree (the row sets it; `cache` reuses it).
    pub tree: Option<ArbolId>,
    /// Only rows carrying one can yield a `Red`.
    pub attribution: Option<Attribution>,
    /// Test names from the report (may come empty).
    pub tests: Vec<TestId>,
    /// `NoVerdict` cause.
    pub cause: Option<String>,
    /// Incremental run selection.
    pub selection: Option<String>,
}

/// The 13 values of the old book, origin and verdict never mixed.
pub const KNOWN: &[&str] = &[
    "ok",
    "verde",
    "total",
    "ok-incremental",
    "cache",
    "rojo",
    "tope",
    "excepcion",
    "vacia",
    "carga",
    "error",
    "rechazo",
    "reemplazado",
];
const GREEN: &[&str] = &["ok", "verde", "total"];
const INCREMENTAL: &[&str] = &["ok-incremental"];
const CACHE: &[&str] = &["cache"];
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

/// Is this one of the 13 historical values? (total over the catalog).
#[must_use]
pub fn is_known_value(result: &str) -> bool {
    GREEN.contains(&result)
        || INCREMENTAL.contains(&result)
        || CACHE.contains(&result)
        || RED.contains(&result)
}

/// Is this a red value of the catalog? (mechanical refusals only fire on reds).
#[must_use]
pub fn es_rojo(result: &str) -> bool {
    RED.contains(&result)
}

/// Total mapping: `(verdict, origin)` for each historical value.
///
/// A red without attribution degrades to `NoVerdict`, never to a default
/// `Head` (MERGE-ROJO-ATRIBUCION-VIVA). An unknown value is an error, not green.
pub fn from_result(result: &str, ctx: &Context) -> Result<(Verdict, Origin), Error> {
    if GREEN.contains(&result) {
        return Ok((Verdict::Green, Origin::Run));
    }
    if INCREMENTAL.contains(&result) {
        let selection = ctx.selection.clone().unwrap_or_else(|| result.to_string());
        return Ok((Verdict::Green, Origin::Incremental { selection }));
    }
    if CACHE.contains(&result) {
        let from = ctx
            .tree
            .clone()
            .ok_or_else(|| Error::Payload("cache without source tree".to_string()))?;
        return Ok((Verdict::Green, Origin::Cache { from }));
    }
    if RED.contains(&result) {
        let Some(attribution) = ctx.attribution else {
            return Ok((
                Verdict::NoVerdict {
                    cause: format!("{result} without attribution"),
                },
                Origin::Run,
            ));
        };
        return Ok((
            Verdict::Red {
                attribution,
                tests: ctx.tests.clone(),
            },
            Origin::Run,
        ));
    }
    Err(Error::UnknownResult(result.to_string()))
}

/// Inverse projection for `gates.jsonl`: always one of the 13 values.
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
    fn catalog_is_total() {
        assert_eq!(
            GREEN.len() + INCREMENTAL.len() + CACHE.len() + RED.len(),
            13
        );
        for value in GREEN.iter().chain(INCREMENTAL).chain(CACHE).chain(RED) {
            assert!(is_known_value(value));
            if *value != "cache" {
                assert!(from_result(value, &Context::default()).is_ok());
            }
        }
        assert!(from_result("new", &Context::default()).is_err());
    }

    #[test]
    fn red_without_attribution_is_never_guessed() {
        let (v, o) = from_result("rojo", &Context::default()).expect("red maps");
        assert_eq!(
            v,
            Verdict::NoVerdict {
                cause: "rojo without attribution".to_string()
            }
        );
        assert_eq!(o, Origin::Run);
    }

    #[test]
    fn cache_and_origin_stay_apart() {
        let tree = ArbolId::nuevo("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
            .unwrap_or_else(|_| unreachable!());
        let ctx = Context {
            tree: Some(tree.clone()),
            selection: Some("one::step".to_string()),
            ..Context::default()
        };
        assert_eq!(
            from_result("cache", &ctx).expect("cache with tree"),
            (Verdict::Green, Origin::Cache { from: tree })
        );
        assert_eq!(
            from_result("ok-incremental", &ctx).expect("incremental").1,
            Origin::Incremental {
                selection: "one::step".to_string()
            }
        );
    }

    #[test]
    fn the_environment_mark_is_neither_green_nor_red() {
        assert!(is_environment_result(ENVIRONMENT_DEPENDENT));
        assert!(!is_environment_result("rojo"));
        assert!(!es_verde(
            ENVIRONMENT_DEPENDENT,
            Some("abc"),
            &[],
            Some("completa"),
            true,
            false,
            false
        ));
        assert!(!es_rojo(ENVIRONMENT_DEPENDENT));
        assert!(!is_known_value(ENVIRONMENT_DEPENDENT));
        assert!(from_result(ENVIRONMENT_DEPENDENT, &Context::default()).is_err());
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
