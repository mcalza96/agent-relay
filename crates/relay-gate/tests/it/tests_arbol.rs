//! Ratchet (SELECCION-ARBOL): a test under `crates/*/tests` that joins the
//! `crates/` directory reads every crate, not only its own, so the delivery
//! selection must run it always: it goes in `tests_arbol` of
//! `.agent-relay/proyecto.toml`. This check is itself declared there
//! (`-p relay-gate --test it -E 'test(/^tests_arbol::/)'`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

/// (crate, test binary, module, source file) of every test source under
/// `crates/*/tests`, sorted. The binary is the first component after
/// `tests/`: the file stem for `tests/<name>.rs`, the directory for
/// `tests/<dir>/...` (the consolidated `it` binary). The module is the
/// first component after the binary directory (the file stem when the file
/// sits directly under it, as in `tests/it/<mod>.rs`), or `None` for a
/// standalone binary file, whose test names carry no module prefix.
fn test_sources(raiz: &Path) -> Vec<(String, String, Option<String>, PathBuf)> {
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

fn recorrer(
    dir: &Path,
    tests: &Path,
    krate: &str,
    out: &mut Vec<(String, String, Option<String>, PathBuf)>,
) {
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
            let componentes: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            let (bin, modulo) = if componentes.len() == 1 {
                (
                    ruta.file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    None,
                )
            } else {
                let resto = &componentes[1..];
                let modulo = if resto.len() == 1 {
                    ruta.file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                } else {
                    resto[0].clone()
                };
                (componentes[0].clone(), Some(modulo))
            };
            out.push((krate.to_string(), bin, modulo, ruta));
        }
    }
}

/// The test source joins the `crates/` directory (`root.join("crates")` and
/// the like): it reads the workspace, not only its own crate. It also
/// counts when it reaches sibling crates without naming `crates`:
/// `CARGO_MANIFEST_DIR.parent()` is the crates dir, and joining each
/// sibling's `src` from there walks other crates' source
/// ([`walks_sibling_src_via_parent`]).
fn recorre_crates(ruta: &Path) -> bool {
    std::fs::read_to_string(ruta)
        .is_ok_and(|texto| texto.contains("\"crates\"") || walks_sibling_src_via_parent(&texto))
}

/// True when the source arrives at sibling crates via `.parent()` on the
/// manifest dir, joins a `src` directory, and walks it with `read_dir`.
/// All three shapes are required: a single-file read (no `read_dir`) and a
/// tempdir or scratch walk (no `src` join) do not count.
fn walks_sibling_src_via_parent(texto: &str) -> bool {
    texto.contains("read_dir") && texto.contains(".join(\"src\")") && arrives_via_parent(texto)
}

/// True when a `Path::new(env!("CARGO_MANIFEST_DIR"))` (or `PathBuf::from`)
/// expression is followed by `.parent()` within the next 240 bytes: the
/// manifest dir's parent is the `crates/` directory itself.
fn arrives_via_parent(texto: &str) -> bool {
    const MANIFEST: &str = "env!(\"CARGO_MANIFEST_DIR\")";
    texto.match_indices(MANIFEST).any(|(idx, _)| {
        let mut from = idx.saturating_sub(64);
        while from < idx && texto.get(from..idx).is_none() {
            from += 1;
        }
        let before = texto.get(from..idx).unwrap_or("");
        let from_manifest = before.contains("Path::new(") || before.contains("PathBuf::from(");
        let mut to = (idx + MANIFEST.len() + 240).min(texto.len());
        while to > idx && texto.get(idx..to).is_none() {
            to -= 1;
        }
        let after = texto.get(idx..to).unwrap_or("");
        from_manifest && after.contains(".parent()")
    })
}

/// (crate, binary, module) declared by each nextest selector: `-p X --test Y`
/// declares exactly that binary; `-p X` alone declares every binary of X.
/// A `-E 'test(/^<mod>::/)'` filter narrows the declaration to that module
/// of the binary (`None` when the selector has no such filter: it declares
/// the whole binary).
fn declarados(selectores: &[String]) -> Vec<(String, Option<String>, Option<String>)> {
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
            let modulo = tras("-E").and_then(|filtro| {
                let inicio = filtro.find("test(/^")? + "test(/^".len();
                let resto = &filtro[inicio..];
                let modulo = &resto[..resto.find("::")?];
                let valido = !modulo.is_empty()
                    && modulo
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_');
                valido.then(|| modulo.to_string())
            });
            out.push((krate, tras("--test"), modulo));
        }
    }
    out
}

/// One line per test source that reads `crates/` and whose (crate, binary,
/// module) is not declared, naming the selector to add. Empty: every tree
/// test is in the list. A selector for the same binary under another
/// module's filter does not declare this file's module.
fn no_declarados(raiz: &Path, selectores: &[String]) -> Vec<String> {
    let declarados = declarados(selectores);
    test_sources(raiz)
        .into_iter()
        .filter(|(_, _, _, ruta)| recorre_crates(ruta))
        .filter(|(krate, bin, modulo, _)| {
            !declarados.iter().any(|(k, b, m)| {
                k == krate
                    && (b.is_none() || b.as_deref() == Some(bin.as_str()))
                    && match modulo {
                        Some(modulo) => m.is_none() || m.as_deref() == Some(modulo.as_str()),
                        None => m.is_none(),
                    }
            })
        })
        .map(|(krate, bin, _, ruta)| {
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

/// Writes one synthetic test source under `crates/relay-x/tests`.
fn escribe_fuente(tmp: &Path, contenido: &str) {
    let tests = tmp.join("crates/relay-x/tests/it");
    std::fs::create_dir_all(&tests).unwrap();
    std::fs::write(tests.join("recorre.rs"), contenido).unwrap();
}

#[test]
fn a_test_reaching_sibling_src_via_parent_is_named() {
    let tmp = tempfile::tempdir().unwrap();
    escribe_fuente(
        tmp.path(),
        "fn contar(dir: &std::path::Path) {\n    \
         for e in std::fs::read_dir(dir).unwrap().flatten() {\n        \
         if e.path().is_dir() { contar(&e.path()); }\n    }\n}\n\
         #[test]\nfn t() {\n    \
         let crates = std::path::Path::new(env!(\"CARGO_MANIFEST_DIR\"))\n        \
         .parent().expect(\"crates dir\");\n    \
         for c in [\"relay-x\", \"relay-y\"] {\n        \
         contar(&crates.join(c).join(\"src\"));\n    }\n}\n",
    );
    let faltan = no_declarados(tmp.path(), &[]);
    assert_eq!(faltan.len(), 1, "{faltan:?}");
    assert!(faltan[0].contains("-p relay-x --test it"), "{faltan:?}");
}

#[test]
fn a_sibling_src_test_declared_only_by_another_module_filter_is_named() {
    let tmp = tempfile::tempdir().unwrap();
    escribe_fuente(
        tmp.path(),
        "#[test]\nfn t() {\n    \
         let crates = std::path::Path::new(env!(\"CARGO_MANIFEST_DIR\"))\n        \
         .parent().expect(\"crates dir\");\n    \
         for e in std::fs::read_dir(crates.join(\"relay-y\").join(\"src\")).unwrap().flatten() {\n        \
         let _ = e.path();\n    }\n}\n",
    );
    let otro_modulo = ["-p relay-x --test it -E 'test(/^otro_modulo::/)'".to_string()];
    assert_eq!(no_declarados(tmp.path(), &otro_modulo).len(), 1);
    let propio = ["-p relay-x --test it -E 'test(/^recorre::/)'".to_string()];
    assert!(no_declarados(tmp.path(), &propio).is_empty());
    let sin_filtro = ["-p relay-x --test it".to_string()];
    assert!(no_declarados(tmp.path(), &sin_filtro).is_empty());
}

#[test]
fn a_single_file_read_via_parent_is_not_named() {
    let tmp = tempfile::tempdir().unwrap();
    escribe_fuente(
        tmp.path(),
        "#[test]\nfn t() {\n    \
         let crates = std::path::Path::new(env!(\"CARGO_MANIFEST_DIR\"))\n        \
         .parent().expect(\"crates dir\");\n    \
         let texto = std::fs::read_to_string(crates.join(\"relay-y\").join(\"src\").join(\"lib.rs\")).unwrap();\n    \
         assert!(texto.contains(\"pub\"));\n}\n",
    );
    assert!(no_declarados(tmp.path(), &[]).is_empty());
}

#[test]
fn a_walk_without_a_src_join_via_parent_is_not_named() {
    let tmp = tempfile::tempdir().unwrap();
    escribe_fuente(
        tmp.path(),
        "fn pase(dir: &std::path::Path) {\n    \
         for e in std::fs::read_dir(dir).unwrap().flatten() {\n        \
         if e.path().is_dir() { pase(&e.path()); }\n    }\n}\n\
         #[test]\nfn t() {\n    \
         let raiz = std::path::Path::new(env!(\"CARGO_MANIFEST_DIR\"))\n        \
         .parent().and_then(|p| p.parent()).expect(\"root\").to_path_buf();\n    \
         pase(&raiz.join(\"target/relay-tmp\"));\n}\n",
    );
    assert!(no_declarados(tmp.path(), &[]).is_empty());
}
