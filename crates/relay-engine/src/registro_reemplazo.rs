//! D-332 replacement check of `registrar-pr` (REEMPLAZO-CHEQUEO-NATIVO). The
//! PR body maps every deleted Python test to a native one:
//! `Replacement: crates/<crate>/<path>.rs::<test>`. Everything here is fatal
//! at registration, like the other pre-signature checks.

use relay_git::arbol::Git;
use std::collections::BTreeSet;
use std::path::Path;

/// `(crate, path, test)` of a well formed `Replacement:` line.
fn parse_linea(linea: &str) -> Option<(String, String, String)> {
    let dest = linea.strip_prefix("Replacement: ")?.trim_end();
    let (ruta, test) = dest.rsplit_once("::")?;
    let mut partes = ruta.split('/');
    let (raiz, krate) = (partes.next()?, partes.next()?);
    let resto: Vec<&str> = partes.collect();
    let ident = !test.is_empty()
        && !test.starts_with(|c: char| c.is_ascii_digit())
        && test.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let ruta_ok = raiz == "crates"
        && !krate.is_empty()
        && ruta.ends_with(".rs")
        && resto.last().is_some_and(|f| f.len() > 3)
        && resto.iter().all(|p| !p.is_empty() && *p != "..");
    (ruta_ok && ident).then(|| (krate.to_string(), ruta.to_string(), test.to_string()))
}

/// Source of the `#[test] fn <test>` item (up to the next `#[test]`).
fn cuerpo_test<'a>(fuente: &'a str, test: &str) -> Option<&'a str> {
    let marca = format!("fn {test}(");
    let mut pendiente = false;
    let mut inicio = None;
    let mut off = 0;
    for linea in fuente.split_inclusive('\n') {
        let t = linea.trim();
        if let Some(i) = inicio {
            if t.starts_with("#[test]") {
                return Some(&fuente[i..off]);
            }
        } else if t.starts_with("#[test]") {
            pendiente = true;
        } else if pendiente && t.contains(&marca) {
            inicio = Some(off);
        } else if !(t.starts_with("#[") || t.starts_with("//") || t.is_empty()) {
            pendiente = false;
        }
        off += linea.len();
    }
    inicio.map(|i| &fuente[i..])
}

/// Python test names deleted by the diff (not re-added in the same file).
fn py_borrados(git: &dyn Git, project: &Path, rango: &str) -> Result<BTreeSet<String>, String> {
    let d = git
        .correr(
            project,
            &["diff", "-U0", "--no-renames", rango, "--", "*.py"],
        )
        .map_err(|e| e.to_string())?;
    let (mut fuera, mut altas, mut bajas) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    let mut cierra = |altas: &mut BTreeSet<String>, bajas: &mut BTreeSet<String>| {
        fuera.extend(bajas.difference(altas).cloned());
        altas.clear();
        bajas.clear();
    };
    for l in d.lines() {
        if l.starts_with("diff --git") {
            cierra(&mut altas, &mut bajas);
        } else if let Some(r) = l.strip_prefix('-').filter(|_| !l.starts_with("---")) {
            if let Some(n) = nombre_test(r) {
                bajas.insert(n);
            }
        } else if let Some(r) = l.strip_prefix('+').filter(|_| !l.starts_with("+++")) {
            if let Some(n) = nombre_test(r) {
                altas.insert(n);
            }
        }
    }
    cierra(&mut altas, &mut bajas);
    Ok(fuera)
}

fn nombre_test(l: &str) -> Option<String> {
    let r = l.trim_start().strip_prefix("def ")?;
    let n = r.split('(').next()?.trim();
    n.starts_with("test").then(|| n.to_string())
}

/// `(total, rust test lines added, python test lines deleted)` of the diff.
fn medir(git: &dyn Git, project: &Path, rango: &str) -> Result<(i64, i64, i64), String> {
    let n = git
        .correr(project, &["diff", "--numstat", "--no-renames", rango])
        .map_err(|e| e.to_string())?;
    let (mut total, mut rust_tests, mut py_tests) = (0i64, 0i64, 0i64);
    for l in n.lines() {
        let p: Vec<&str> = l.split('\t').collect();
        let (Some(Ok(a)), Some(Ok(b)), Some(f)) = (
            p.first().map(|x| x.parse::<i64>()),
            p.get(1).map(|x| x.parse::<i64>()),
            p.get(2),
        ) else {
            continue;
        };
        let es_test = f.split('/').any(|c| c == "tests");
        if f.ends_with(".py") {
            total += a - b;
            if es_test {
                py_tests += b;
            }
        } else if f.ends_with(".rs") {
            total += a - b;
            if es_test {
                rust_tests += a;
            }
        }
    }
    Ok((total, rust_tests, py_tests))
}

/// `Excepción: M-NNN` must cite a real `| M-NNN |` row of the inbox.
fn excepcion_real(cuerpo: &str, inbox: &Path) -> Result<(), String> {
    let Some(linea) = cuerpo.lines().find(|l| l.starts_with("Excepción:")) else {
        return Err(String::new());
    };
    let id = linea["Excepción:".len()..].trim();
    let valido = id
        .strip_prefix("M-")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    if !valido {
        return Err(format!(
            "malformed exception line `{linea}`; expected `Excepción: M-NNN`"
        ));
    }
    if crate::decision_dueno::filas_buzon(inbox)
        .iter()
        .any(|(_, mid, _, _)| mid == id)
    {
        Ok(())
    } else {
        Err(format!("`Excepción: {id}` cites no message in the inbox"))
    }
}

/// Runs the whole check over the PR `body` and the `base...head` diff.
pub fn exigir_reemplazos(
    git: &dyn Git,
    project: &Path,
    base: &str,
    head: &str,
    cuerpo: &str,
    inbox: &Path,
) -> Result<(), String> {
    let rango = format!("{base}...{head}");
    let mut destinos = Vec::new();
    for l in cuerpo.lines().filter(|l| l.starts_with("Replacement:")) {
        let Some(d) = parse_linea(l) else {
            return Err(format!(
                "malformed Replacement line `{l}`; expected \
                 `Replacement: crates/<crate>/<path>.rs::<test>` and nothing after"
            ));
        };
        destinos.push(d);
    }
    let mut textos = String::from(cuerpo);
    for (krate, ruta, test) in &destinos {
        let fuente = git
            .correr(project, &["show", &format!("{head}:{ruta}")])
            .unwrap_or_default();
        let archivo = ruta
            .rsplit('/')
            .next()
            .unwrap_or("")
            .trim_end_matches(".rs");
        let Some(c) = cuerpo_test(&fuente, test) else {
            return Err(format!(
                "Replacement target missing: {krate}::{archivo}::{test} has no `#[test] fn {test}` in the head"
            ));
        };
        textos.push_str(c);
    }
    for py in py_borrados(git, project, &rango)? {
        if !textos.contains(&py) {
            return Err(format!(
                "deleted Python test `{py}` has no Replacement: name it in the destination \
                 test or the PR body and add a `Replacement:` line"
            ));
        }
    }
    let (total, rust_tests, py_tests) = medir(git, project, &rango)?;
    let ratio_ok = rust_tests * 2 <= py_tests;
    if total < 0 && ratio_ok {
        return Ok(());
    }
    excepcion_real(cuerpo, inbox).map_err(|e| {
        let causa = format!(
            "D-332 total {total:+} (needs < 0), Rust tests {rust_tests} vs {py_tests} deleted \
             Python test lines (needs <= 50%)"
        );
        if e.is_empty() {
            format!("{causa}; add `Excepción: M-NNN` citing the owner's message")
        } else {
            format!("{causa}; {e}")
        }
    })
}
