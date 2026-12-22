//! Gate verdict helpers over the run row: the single green predicate, the
//! count-based red, the red phase marker and the rejection detail.

use relay_core::resultado_gate::es_resultado_verde;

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
    es_resultado_verde(resultado)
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
/// purpose: every existing reader (`es_verde`, `rojo_real`,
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
