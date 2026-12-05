//! Unified-diff parse: added/removed/hunks per path (`_diff`).
//!
//! Ports `prefirma._diff` exactly: same headers, same `+++`/`---` guards,
//! lines before the first `diff --git` ignored.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Added/removed lines and `(old, new)` hunks of one path.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ArchivoDiff {
    /// `+` lines without the marker.
    #[serde(default)]
    pub added: Vec<String>,
    /// `-` lines without the marker.
    #[serde(default)]
    pub removed: Vec<String>,
    /// `(old, new)` line groups per `@@` hunk.
    #[serde(default)]
    pub hunks: Vec<(Vec<String>, Vec<String>)>,
}

/// Parse `git diff --unified=3` output into path -> [`ArchivoDiff`].
pub fn parse_diff(texto: &str) -> BTreeMap<String, ArchivoDiff> {
    let mut archivos: BTreeMap<String, ArchivoDiff> = BTreeMap::new();
    let mut actual: Option<String> = None;
    let mut hunk: Option<usize> = None;
    for linea in texto.lines() {
        if linea.starts_with("diff --git ") {
            let ruta = match linea.find(" b/") {
                Some(i) => linea[i + 3..].to_string(),
                None => linea.to_string(),
            };
            actual = Some(ruta.clone());
            archivos.entry(ruta).or_default();
            hunk = None;
        } else if linea.starts_with("@@") {
            if let Some(ruta) = &actual {
                if let Some(archivo) = archivos.get_mut(ruta) {
                    archivo.hunks.push((vec![], vec![]));
                    hunk = Some(archivo.hunks.len() - 1);
                }
            }
        } else if let Some(ruta) = &actual {
            if let Some(archivo) = archivos.get_mut(ruta) {
                if let Some(contenido) = linea.strip_prefix('+') {
                    if !linea.starts_with("+++") {
                        archivo.added.push(contenido.to_string());
                        if let Some(i) = hunk {
                            archivo.hunks[i].1.push(contenido.to_string());
                        }
                    }
                } else if let Some(contenido) = linea.strip_prefix('-') {
                    if !linea.starts_with("---") {
                        archivo.removed.push(contenido.to_string());
                        if let Some(i) = hunk {
                            archivo.hunks[i].0.push(contenido.to_string());
                        }
                    }
                }
            }
        }
    }
    archivos
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn parsea_hunks_y_marcadores() {
        let diff = "diff --git a/x.py b/x.py\n--- a/x.py\n+++ b/x.py\n@@ -1,2 +1,2 @@\n vieja\n-vieja2\n+nueva\n";
        let archivos = parse_diff(diff);
        let x = &archivos["x.py"];
        assert_eq!(x.added, vec!["nueva"]);
        assert_eq!(x.removed, vec!["vieja2"]);
        assert_eq!(x.hunks.len(), 1);
        assert_eq!(x.hunks[0].0, vec!["vieja2"]);
        assert_eq!(x.hunks[0].1, vec!["nueva"]);
    }

    #[test]
    fn ignora_lineas_antes_del_primer_diff() {
        let archivos = parse_diff("basura\ndiff --git a/a b/a\n@@ -0,0 +1 @@\n+hola\n");
        assert_eq!(archivos.len(), 1);
        assert_eq!(archivos["a"].added, vec!["hola"]);
    }
}
