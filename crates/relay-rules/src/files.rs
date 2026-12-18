//! Repo-file rules: net Python lines (pure half).
//!
//! Ports the git-free decision `_neto_python` of `worktree/pr_boundary.py`.
//! The caller gathers the numstat text.

/// Net Python lines of code outside `tests/` (`_neto_python`).
///
/// `numstat` is `git diff --numstat --no-renames` output. Binary rows (`-`),
/// non-`.py` rows and anything under a `tests/` path component stay out,
/// exactly like the Python loop.
pub fn neto_python(numstat: &str) -> i64 {
    let mut neto = 0i64;
    for linea in numstat.lines() {
        let partes: Vec<&str> = linea.split('\t').collect();
        if partes.len() != 3 || !partes[2].ends_with(".py") {
            continue;
        }
        if partes[0].contains('-') || partes[1].contains('-') {
            continue;
        }
        if partes[2].split('/').any(|p| p == "tests") {
            continue;
        }
        let (Ok(altas), Ok(bajas)) = (partes[0].parse::<i64>(), partes[1].parse::<i64>()) else {
            continue;
        };
        neto += altas - bajas;
    }
    neto
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    use super::*;

    #[test]
    fn neto_ignora_tests_y_binarios() {
        let numstat = "4\t0\tscripts/worktree/nuevo.py\n\
                       5\t0\tscripts/tests/test_a.py\n\
                       -\t-\tbinario.py\n\
                       1\t0\tfuera.txt\n";
        assert_eq!(neto_python(numstat), 4);
    }
}
