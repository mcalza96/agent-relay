//! Pre-execution red routing: prose, tests and the no-production case.
//!
//! Ports the pure slices of `gate/runner.py` (`_solo_prosa`, `_tests_del_pr`,
//! the `SOLO_TESTS` head of `_rojo_sin_fix`) and the `es_test` half of
//! `core/receipt_contract.py` (`pruebas_en_diff`). Git (`diff --name-only`,
//! `ls-tree`) and the cache stay caller-side; every function here is pure
//! over gathered lists.

use std::collections::BTreeSet;

/// Automatic exception: the PR carries no production delta.
pub const SOLO_TESTS: &str = "solo tests: sin delta de producción";

/// What counts as a test when the project declares no `tests_glob`.
pub const TESTS_GLOB_DEFAULT: &str = "*/tests/*,tests/*,*/test/*,test/*,*/__tests__/*,__tests__/*,\
*/spec/*,spec/*,*/test_*,test_*,*_test.*,*.test.*,*.spec.*,*Test.java,*_spec.rb";

/// `ES_PROSA`: prose is not production.
pub fn es_prosa(ruta: &str) -> bool {
    ruta.ends_with(".md")
}

/// `ES_SOPORTE`: support files never run alone (`__init__`/`conftest`).
pub fn es_soporte(ruta: &str) -> bool {
    let cola = ruta.rsplit('/').next().unwrap_or(ruta);
    ["__init__.", "conftest."]
        .iter()
        .any(|pref| cola.starts_with(pref) && cola.len() > pref.len())
}

/// True when the diff touches only prose (`_solo_prosa`).
pub fn solo_prosa(cambiados: &[String]) -> bool {
    !cambiados.is_empty() && cambiados.iter().all(|p| es_prosa(p))
}

/// Test paths of the PR that still exist at head (`_tests_del_pr`).
///
/// `cambiados` is `git diff --name-only --no-renames` output; `en_head` is
/// `git ls-tree -r --name-only` at head; `globs` is the comma-separated
/// `tests_glob` contract. Sorted, without support files, exactly like Python.
pub fn tests_del_pr(cambiados: &[String], en_head: &BTreeSet<String>, globs: &str) -> Vec<String> {
    let mut candidatos: Vec<String> = cambiados
        .iter()
        .filter(|p| es_test(p, globs) && !es_soporte(p))
        .cloned()
        .collect();
    candidatos.sort();
    candidatos.dedup();
    candidatos
        .into_iter()
        .filter(|p| en_head.contains(p))
        .collect()
}

/// The `SOLO_TESTS` head of `_rojo_sin_fix`: with no `--sin-rojo` reason and
/// a `tests_glob` contract, an all-tests diff takes the prose path without
/// a classifier. Returns the exception text, if it applies.
pub fn ruta_solo_tests(
    cambiados: &[String],
    hay_tests_glob: bool,
    globs: &str,
) -> Option<&'static str> {
    if !hay_tests_glob || cambiados.is_empty() || !cambiados.iter().all(|p| es_test(p, globs)) {
        return None;
    }
    Some(SOLO_TESTS)
}

/// Diff paths the contract treats as tests (`pruebas_en_diff`).
///
/// `diff` is unified-diff text; the path parse (` a/` then ` b/`) mirrors
/// the contract exactly, including its quirk with quoted paths.
pub fn pruebas_en_diff(diff: &str, globs: &str) -> Vec<String> {
    let mut rutas = vec![];
    for linea in diff.lines() {
        if !linea.starts_with("diff --git ") {
            continue;
        }
        // Python splits the whole line on " a/": the space after `--git` counts.
        let tras_a = match linea.find(" a/") {
            Some(i) => &linea[i + 3..],
            None => linea,
        };
        let ruta = match tras_a.find(" b/") {
            Some(i) => &tras_a[..i],
            None => tras_a,
        };
        if !rutas.contains(&ruta.to_string()) && es_test(ruta, globs) {
            rutas.push(ruta.to_string());
        }
    }
    rutas
}

/// The single judge of "what is a test" (`es_test`).
///
/// Any blank-separated... comma-separated `tests_glob` pattern matching
/// (case-sensitive `fnmatch`, `*` crossing `/` like Python).
pub fn es_test(ruta: &str, globs_csv: &str) -> bool {
    globs_csv.split(',').any(|g| {
        let patron = g.trim();
        !patron.is_empty() && fnmatch(patron, ruta)
    })
}

/// Case-sensitive `fnmatch`: `*`, `?` and `[...]` (with `[!...]`).
#[must_use]
pub fn fnmatch(patron: &str, texto: &str) -> bool {
    let p: Vec<char> = patron.chars().collect();
    let t: Vec<char> = texto.chars().collect();
    let mut pi = 0usize;
    let mut ti = 0usize;
    let mut estrella: Option<usize> = None;
    let mut retoma = 0usize;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '[' {
            let Some(fin) = p[pi..].iter().position(|&c| c == ']') else {
                return false;
            };
            if coincide_clase(&p[pi + 1..pi + fin], t[ti]) {
                pi += fin + 1;
                ti += 1;
            } else if let Some(s) = estrella {
                pi = s + 1;
                retoma += 1;
                ti = retoma;
            } else {
                return false;
            }
        } else if pi < p.len() && p[pi] == '*' {
            estrella = Some(pi);
            pi += 1;
            retoma = ti;
        } else if let Some(s) = estrella {
            pi = s + 1;
            retoma += 1;
            ti = retoma;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// One `[...]` class against one char (ranges and `!` negation included).
fn coincide_clase(clase: &[char], c: char) -> bool {
    if clase.is_empty() {
        return false;
    }
    let (negada, cuerpo) = match clase[0] {
        '!' | '^' => (true, &clase[1..]),
        _ => (false, clase),
    };
    let mut i = 0;
    let mut coincide = false;
    while i < cuerpo.len() {
        if i + 2 < cuerpo.len() && cuerpo[i + 1] == '-' {
            if cuerpo[i] <= c && c <= cuerpo[i + 2] {
                coincide = true;
            }
            i += 3;
        } else {
            if cuerpo[i] == c {
                coincide = true;
            }
            i += 1;
        }
    }
    coincide != negada
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn prosa_y_soporte() {
        assert!(es_prosa("docs/nota.md"));
        assert!(!es_prosa("scripts/a.py"));
        assert!(es_soporte("scripts/tests/__init__.py"));
        assert!(es_soporte("conftest.py"));
        assert!(!es_soporte("scripts/a.py"));
        // The rule is the stem before an extension: a bare stem or a
        // dotted file whose last stem is `conftest` is not support.
        assert!(!es_soporte("conftest"));
        assert!(!es_soporte("pkg/__init__"));
        assert!(!es_soporte("pkg/foo.conftest.py"));
    }

    #[test]
    fn ruta_solo_tests_todo_tests() {
        let cambiados = vec!["scripts/tests/test_a.py".to_string()];
        assert_eq!(
            ruta_solo_tests(&cambiados, true, "scripts/tests/*.py"),
            Some(SOLO_TESTS)
        );
        assert_eq!(
            ruta_solo_tests(&cambiados, false, "scripts/tests/*.py"),
            None
        );
        let mixto = vec![
            "scripts/tests/test_a.py".to_string(),
            "scripts/a.py".to_string(),
        ];
        assert_eq!(ruta_solo_tests(&mixto, true, "scripts/tests/*.py"), None);
        assert_eq!(ruta_solo_tests(&[], true, "scripts/tests/*.py"), None);
    }
    #[test]
    fn solo_prosa_exige_no_vacio() {
        assert!(!solo_prosa(&[]));
        assert!(solo_prosa(&["docs/a.md".to_string()]));
        assert!(!solo_prosa(&[
            "docs/a.md".to_string(),
            "scripts/a.py".to_string()
        ]));
    }

    #[test]
    fn fnmatch_basico() {
        assert!(fnmatch("scripts/tests/*.py", "scripts/tests/test_a.py"));
        assert!(fnmatch("scripts/tests/*.py", "scripts/tests/sub/test_a.py"));
        assert!(!fnmatch("scripts/tests/*.py", "scripts/a.py"));
        assert!(fnmatch("*.md", "docs/nota.md"));
        assert!(!fnmatch("*.md", "scripts/a.py"));
        assert!(fnmatch("test_?.py", "test_a.py"));
        assert!(fnmatch("test_[a-z].py", "test_a.py"));
        assert!(!fnmatch("test_[a-z].py", "test_1.py"));
        assert!(fnmatch("test_[!0-9].py", "test_a.py"));
    }
}
