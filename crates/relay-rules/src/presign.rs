//! Mechanical presign of a PR: three language-agnostic checks before
//! notifying the PO (merge-tree conflict, removed assertions, assertions
//! changed in place). The Python-only checks (private accesses, capas and
//! frontera rows, compaction, deleted docs) read files this repository no
//! longer has and checked nothing on other languages: retired (#2020).
//!
//! All inputs arrive gathered (git and the lock scan stay caller-side).

use std::collections::BTreeMap;

use crate::diff::ArchivoDiff;
use crate::scan::es_afirmacion;
use serde::{Deserialize, Serialize};

/// Everything `chequear` needs, gathered caller-side.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Entrada {
    /// Added/removed/hunks per path (`_diff`).
    #[serde(default)]
    pub archivos: BTreeMap<String, ArchivoDiff>,
    /// `merge-tree` conflicts, or the single failure line.
    #[serde(default)]
    pub conflictos: Vec<String>,
    /// One-line summary from the lock scan (`candados._resumen`).
    #[serde(default)]
    pub borrados_resumen: String,
    /// `(sha, path, line)` removed assertions.
    #[serde(default)]
    pub borrados: Vec<(String, String, String)>,
    /// Test paths (`es_test` per path).
    #[serde(default)]
    pub es_test: BTreeMap<String, bool>,
}

/// The `chequear` result: same shape as before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Salida {
    /// True when nothing returns the PR.
    pub ok: bool,
    /// One line per check (`detalles`).
    pub detalles: Vec<String>,
    /// Findings that return the PR (`devoluciones`).
    pub devoluciones: Vec<String>,
    /// Quoted in the notice without returning (`avisos`).
    pub avisos: Vec<String>,
}

/// Run the three checks.
pub fn chequear(e: &Entrada) -> Salida {
    let modificados = candados_modificados(e);

    let mut devoluciones = vec![];
    if !e.conflictos.is_empty() {
        devoluciones.push(format!(
            "merge-tree: conflicto en {}",
            primeros(&e.conflictos, ", ")
        ));
    }

    let mut avisos = vec![];
    if !e.borrados.is_empty() {
        avisos.push(format!("asserts borrados: {}", e.borrados_resumen));
        for (sha, ruta, linea) in &e.borrados {
            let corto = sha.get(..12).unwrap_or(sha);
            avisos.push(format!("{corto} {ruta}: {linea}"));
        }
    }
    avisos.extend(
        modificados
            .iter()
            .map(|h| format!("prefirma: candado modificado: {h}")),
    );

    Salida {
        detalles: vec![
            format!(
                "merge-tree: {}",
                if e.conflictos.is_empty() {
                    "limpio"
                } else {
                    "conflicto"
                }
            ),
            format!("candados: {} asserts borrados", e.borrados.len()),
            format!(
                "candado modificado: {} asserts cambiados",
                modificados.len()
            ),
        ],
        ok: devoluciones.is_empty(),
        devoluciones,
        avisos,
    }
}

/// Changed asserts of a test that already existed in main.
pub fn candados_modificados(e: &Entrada) -> Vec<String> {
    let mut avisos = vec![];
    for (ruta, datos) in &e.archivos {
        if !e.es_test.get(ruta).copied().unwrap_or(false) {
            continue;
        }
        for (viejas, nuevas) in &datos.hunks {
            let modificadas: Vec<String> = nuevas
                .iter()
                .filter(|l| es_afirmacion(l))
                .map(|l| l.trim().to_string())
                .collect();
            let borradas: Vec<&String> = viejas.iter().filter(|l| es_afirmacion(l)).collect();
            for linea in modificadas.into_iter().take(borradas.len()) {
                avisos.push(format!("{ruta}: {linea}"));
            }
        }
    }
    deduplicar(avisos)
}

/// First five findings joined for a `devoluciones` line (Python takes `[:5]`).
fn primeros(items: &[String], sep: &str) -> String {
    items.iter().take(5).cloned().collect::<Vec<_>>().join(sep)
}

fn deduplicar(items: Vec<String>) -> Vec<String> {
    let mut vistos = std::collections::BTreeSet::new();
    items
        .into_iter()
        .filter(|i| vistos.insert(i.clone()))
        .collect()
}
