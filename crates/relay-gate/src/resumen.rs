//! Summary domain of the JUnit reader: combine and project summaries.
//!
//! The reader (`junit`) produces [`Summary`]; this module joins two of
//! them (`merge`, one per gate phase), projects the count row for the
//! book (`count`), the failure names for the verdict (`failure_names`)
//! and checks the run against the known-failures list (`check_suite`).

use std::collections::BTreeSet;

use crate::junit::{Count, Summary, TestDetail};

/// Gap against the known-failures list: what grew and what got fixed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuiteGap {
    pub added: Vec<String>,
    pub fixed: Vec<String>,
}

/// Names from `fallos_conocidos`: one per line, `#` comments.
#[must_use]
pub fn known_list(text: &str) -> BTreeSet<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// Exact-set check: failures must equal exactly the known ones.
pub fn check_suite(
    failures: &BTreeSet<String>,
    allowed: &BTreeSet<String>,
) -> Result<(), SuiteGap> {
    let added: Vec<String> = failures.difference(allowed).cloned().collect();
    let fixed: Vec<String> = allowed.difference(failures).cloned().collect();
    if added.is_empty() && fixed.is_empty() {
        Ok(())
    } else {
        Err(SuiteGap { added, fixed })
    }
}

/// The count row of a summary, always from the read JUnit.
#[must_use]
pub fn count(summary: Option<&Summary>) -> Option<Count> {
    summary.map(|s| Count {
        corridos: s.tests,
        fallidos: s.fallidos,
        errores: s.errores,
        saltados: s.saltados,
    })
}

/// JUnit names: the single reader of gate failures.
#[must_use]
pub fn failure_names(summary: Option<&Summary>) -> Option<Vec<String>> {
    summary.and_then(|s| {
        if s.nombres.is_empty() {
            None
        } else {
            Some(s.nombres.clone())
        }
    })
}

fn unir<T: Clone>(base: &[T], otro: &[T]) -> Vec<T> {
    let mut fuera = base.to_vec();
    fuera.extend(otro.iter().cloned());
    fuera
}

/// Join two per-test details: one run may declare several JUnit files, and
/// the gate keeps every case of each. Sorted by id so the recorded row is
/// deterministic.
#[must_use]
pub fn merge_details(base: Vec<TestDetail>, other: &[TestDetail]) -> Vec<TestDetail> {
    let mut out = base;
    out.extend(other.iter().cloned());
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Join two summaries: counts add up, names concatenate.
#[must_use]
pub fn merge(primero: Option<Summary>, segundo: &Summary) -> Summary {
    let Some(base) = primero else {
        return segundo.clone();
    };
    let mut lentos = unir(&base.lentos, &segundo.lentos);
    lentos.sort_by(|a, b| {
        b.segundos
            .partial_cmp(&a.segundos)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    lentos.truncate(10);
    Summary {
        tests: base.tests + segundo.tests,
        fallos: base.fallos + segundo.fallos,
        fallidos: base.fallidos + segundo.fallidos,
        errores: base.errores + segundo.errores,
        saltados: base.saltados + segundo.saltados,
        nombres: unir(&base.nombres, &segundo.nombres),
        conocidos: unir(&base.conocidos, &segundo.conocidos),
        errores_mensajes: unir(&base.errores_mensajes, &segundo.errores_mensajes),
        flaky: base.flaky + segundo.flaky,
        lentos,
    }
}
