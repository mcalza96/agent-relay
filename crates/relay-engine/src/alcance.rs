//! Delivery scope (ALCANCE-SOMBRA, owner 2026-12-21): how much code one
//! delivery changes, measured from the structure tool's diff the delivery
//! already runs (`[mapa] duplicados`, `mcview --diff {base} --json`), not
//! from the ticket's text, which a writer can word around.
//!
//! Shadow mode: the measurement is only recorded, one JSON line per
//! delivery in the launcher dir ([`ARCHIVO`]). It never refuses. The cap
//! that will block comes later from these rows set against each request's
//! rounds and minutes in `eventos.db`.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

/// File, under the launcher dir, holding one scope line per delivery.
pub const ARCHIVO: &str = "alcance.jsonl";

/// One changed symbol of the diff: its file and how many callers it has
/// in files the diff did not touch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cambiado {
    pub archivo: String,
    pub fuera: usize,
}

/// The scope of one delivery, counting only non-test code.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Alcance {
    /// Changed symbols (any change kind).
    pub simbolos: usize,
    /// Distinct files holding them.
    pub archivos: usize,
    /// Distinct directories holding them: the language-agnostic module.
    pub modulos: usize,
    /// Callers outside the diff, summed over the changed symbols.
    pub fuera: usize,
}

/// Every changed symbol of one `--diff --json` output; `None` when the
/// output has no `changed_symbols` (an older program, a text provider,
/// a failure), so nothing is recorded rather than a false zero.
#[must_use]
pub fn cambiados(salida: &Value) -> Option<Vec<Cambiado>> {
    let lista = salida.get("changed_symbols")?.as_array()?;
    Some(
        lista
            .iter()
            .filter_map(|c| {
                let loc = c.get("loc")?.as_str()?;
                let archivo = loc.rsplit_once(':').map_or(loc, |(a, _)| a);
                let fuera = c
                    .get("callers_outside_diff")
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
                Some(Cambiado {
                    archivo: archivo.to_string(),
                    fuera,
                })
            })
            .collect(),
    )
}

/// The scope of `cambiados` without the symbols `es_test` claims.
#[must_use]
pub fn medir(cambiados: &[Cambiado], es_test: impl Fn(&str) -> bool) -> Alcance {
    let codigo: Vec<&Cambiado> = cambiados.iter().filter(|c| !es_test(&c.archivo)).collect();
    let archivos: BTreeSet<&str> = codigo.iter().map(|c| c.archivo.as_str()).collect();
    let modulos: BTreeSet<&str> = archivos
        .iter()
        .map(|a| a.rsplit_once('/').map_or("", |(d, _)| d))
        .collect();
    Alcance {
        simbolos: codigo.len(),
        archivos: archivos.len(),
        modulos: modulos.len(),
        fuera: codigo.iter().map(|c| c.fuera).sum(),
    }
}

/// Appends the scope of `pedido`'s delivery at `commit` to [`ARCHIVO`];
/// a failure only loses the measurement.
pub fn registrar(root: &Path, pedido: &str, commit: &str, alcance: &Alcance) {
    let linea = serde_json::json!({
        "pedido": pedido,
        "commit": commit,
        "en": relay_core::tiempo::ahora_iso(),
        "simbolos": alcance.simbolos,
        "archivos": alcance.archivos,
        "modulos": alcance.modulos,
        "fuera": alcance.fuera,
    });
    let dir = relay_engine_base::lanzador::tick::qdir(root);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(ARCHIVO))
        .and_then(|mut f| {
            use std::io::Write as _;
            writeln!(f, "{linea}")
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn salida() -> Value {
        json!({"changed_symbols": [
            {"symbol": "a", "loc": "crates/x/src/m/a.rs:3", "change": "body",
             "callers_outside_diff": ["crates/y/src/b.rs:9", "crates/z/src/c.rs:1"]},
            {"symbol": "b", "loc": "crates/x/src/m/a.rs:40", "change": "added"},
            {"symbol": "c", "loc": "crates/x/src/n.rs:7", "change": "body",
             "callers_outside_diff": ["crates/y/src/b.rs:2"]},
            {"symbol": "t", "loc": "crates/x/tests/it/a.rs:5", "change": "added",
             "callers_outside_diff": ["crates/q/src/q.rs:1"]}
        ]})
    }

    #[test]
    fn counts_code_symbols_files_dirs_and_outside_callers_without_tests() {
        let cs = cambiados(&salida()).unwrap_or_default();
        assert_eq!(cs.len(), 4);
        let a = medir(&cs, |r| r.contains("/tests/"));
        assert_eq!(
            a,
            Alcance {
                simbolos: 3,
                archivos: 2,
                modulos: 2,
                fuera: 3
            }
        );
    }

    #[test]
    fn an_output_without_changed_symbols_measures_nothing() {
        assert_eq!(cambiados(&json!({"verdict": "clean"})), None);
        assert_eq!(cambiados(&Value::Null), None);
    }
}
