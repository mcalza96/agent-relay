//! Path helpers: normalization, relativization, gestion lookup and glob.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

/// `os.path.normpath`, `/` separators, surrounding whitespace trimmed.
pub fn ruta_normal(ruta: &str) -> String {
    let mut partes: Vec<&str> = Vec::new();
    let absoluta = ruta.trim().replace('\\', "/");
    let absoluta = absoluta.trim();
    for comp in absoluta.split('/') {
        match comp {
            "" | "." => {}
            ".." => {
                partes.pop();
            }
            c => partes.push(c),
        }
    }
    let mut out = partes.join("/");
    if absoluta.starts_with('/') {
        out.insert(0, '/');
    }
    out
}

pub(crate) fn realpath(p: &Path) -> String {
    std::fs::canonicalize(p)
        .map(|c| c.to_string_lossy().into_owned())
        .unwrap_or_else(|_| p.to_string_lossy().into_owned())
}

/// Minimal `glob` for `epic-*` (one literal `*` segment).
pub(crate) fn glob_simple(patron: &Path) -> Option<Vec<PathBuf>> {
    let texto = patron.to_string_lossy();
    let (dir, pref, suf) = texto.split_once('*').map(|(a, b)| {
        let dir = std::path::Path::new(a)
            .parent()
            .unwrap_or(std::path::Path::new("."));
        let pref = std::path::Path::new(a)
            .file_name()
            .map_or("", |n| n.to_str().unwrap_or(""));
        (dir.to_path_buf(), pref.to_string(), b.to_string())
    })?;
    let mut out = Vec::new();
    for e in std::fs::read_dir(&dir).ok()? {
        let e = e.ok()?;
        let nombre = e.file_name().to_string_lossy().into_owned();
        if nombre.starts_with(&pref) && nombre.ends_with(&suf) {
            out.push(e.path());
        }
    }
    out.sort();
    Some(out)
}
