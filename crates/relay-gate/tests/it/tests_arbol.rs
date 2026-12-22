//! Ratchet (SELECCION-ARBOL): a test under `crates/*/tests` that joins the
//! `crates/` directory reads every crate, not only its own, so the delivery
//! selection must run it always: it goes in `tests_arbol` of
//! `.agent-relay/proyecto.toml`. This check is itself declared there
//! (`-p relay-gate --test it -E 'test(/^tests_arbol::/)'`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

/// (crate, test binary, source file) of every test source under
/// `crates/*/tests`, sorted. The binary is the first component after
/// `tests/`: the file stem for `tests/<name>.rs`, the directory for
/// `tests/<dir>/...` (the consolidated `it` binary).
fn test_sources(raiz: &Path) -> Vec<(String, String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(entradas) = std::fs::read_dir(raiz.join("crates")) else {
        return out;
    };
    for entrada in entradas.flatten() {
        if !entrada.path().is_dir() {
            continue;
        }
        let krate = entrada.file_name().to_string_lossy().into_owned();
        let tests = entrada.path().join("tests");
        recorrer(&tests, &tests, &krate, &mut out);
    }
    out.sort();
    out
}

fn recorrer(dir: &Path, tests: &Path, krate: &str, out: &mut Vec<(String, String, PathBuf)>) {
    let Ok(entradas) = std::fs::read_dir(dir) else {
        return;
    };
    for entrada in entradas.flatten() {
        let ruta = entrada.path();
        if ruta.is_dir() {
            recorrer(&ruta, tests, krate, out);
        } else if ruta.extension().is_some_and(|e| e == "rs") {
            let Ok(rel) = ruta.strip_prefix(tests) else {
                continue;
            };
            let bin = if rel.components().count() == 1 {
                ruta.file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            } else {
                rel.components()
                    .next()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .unwrap_or_default()
            };
            out.push((krate.to_string(), bin, ruta));
        }
    }
}

/// The test source joins the `crates/` directory (`root.join("crates")` and
/// the like): it reads the workspace, not only its own crate.
fn recorre_crates(ruta: &Path) -> bool {
    std::fs::read_to_string(ruta).is_ok_and(|texto| texto.contains("\"crates\""))
}

/// (crate, binary) declared by each nextest selector: `-p X --test Y`
/// declares exactly that binary; `-p X` alone declares every binary of X.
fn declarados(selectores: &[String]) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    for selector in selectores {
        let tokens: Vec<&str> = selector.split_whitespace().collect();
        let tras = |flag: &str| {
            tokens
                .iter()
                .position(|t| *t == flag)
                .and_then(|i| tokens.get(i + 1))
                .map(|v| (*v).to_string())
        };
        if let Some(krate) = tras("-p") {
            out.push((krate, tras("--test")));
        }
    }
    out
}

/// One line per test source that reads `crates/` and whose (crate, binary)
/// is not declared, naming the selector to add. Empty: every tree test is
/// in the list.
fn no_declarados(raiz: &Path, selectores: &[String]) -> Vec<String> {
    let declarados = declarados(selectores);
    test_sources(raiz)
        .into_iter()
        .filter(|(_, _, ruta)| recorre_crates(ruta))
        .filter(|(krate, bin, _)| {
            !declarados
                .iter()
                .any(|(k, b)| k == krate && (b.is_none() || b.as_deref() == Some(bin.as_str())))
        })
        .map(|(krate, bin, ruta)| {
            let rel = ruta.strip_prefix(raiz).unwrap_or(&ruta);
            format!(
                "{} recorre crates/ y no está declarado: agrega \"-p {krate} --test {bin}\" \
                 a tests_arbol (.agent-relay/proyecto.toml)",
                relay_core::fs::ruta_externa(rel)
            )
        })
        .collect()
}

#[test]
fn todo_test_que_recorre_crates_esta_declarado() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let config = relay_config::proyecto::leer(&raiz).expect("proyecto.toml parses");
    let faltan = no_declarados(&raiz, &config.tests_arbol);
    assert!(faltan.is_empty(), "{}", faltan.join("\n"));
}

#[test]
fn un_test_de_arbol_nuevo_sin_declarar_se_nombra() {
    let tmp = tempfile::tempdir().unwrap();
    let tests = tmp.path().join("crates/relay-x/tests");
    std::fs::create_dir_all(&tests).unwrap();
    std::fs::write(
        tests.join("recorre.rs"),
        "fn raiz() -> std::path::PathBuf {\n    \
         std::path::Path::new(env!(\"CARGO_MANIFEST_DIR\")).join(\"../..\").join(\"crates\")\n}\n",
    )
    .unwrap();
    let faltan = no_declarados(tmp.path(), &[]);
    assert_eq!(faltan.len(), 1, "{faltan:?}");
    assert!(
        faltan[0].contains("crates/relay-x/tests/recorre.rs"),
        "{faltan:?}"
    );
    assert!(
        faltan[0].contains("-p relay-x --test recorre"),
        "{faltan:?}"
    );
}

#[test]
fn un_test_declarado_no_se_reporta() {
    let tmp = tempfile::tempdir().unwrap();
    let tests = tmp.path().join("crates/relay-x/tests");
    std::fs::create_dir_all(&tests).unwrap();
    std::fs::write(
        tests.join("recorre.rs"),
        "fn raiz() -> std::path::PathBuf {\n    \
         std::path::Path::new(env!(\"CARGO_MANIFEST_DIR\")).join(\"../..\").join(\"crates\")\n}\n",
    )
    .unwrap();
    assert!(no_declarados(tmp.path(), &["-p relay-x --test recorre".to_string()]).is_empty());
}
