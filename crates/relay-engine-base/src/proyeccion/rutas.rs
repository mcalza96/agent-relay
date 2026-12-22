//! Path helpers: gestion lookup and glob.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

pub fn realpath(p: &Path) -> String {
    relay_core::fs::canonical(p)
        .map(|c| {
            relay_core::fs::sin_verbatim(&c)
                .to_string_lossy()
                .into_owned()
        })
        .unwrap_or_else(|_| p.to_string_lossy().into_owned())
}

/// Minimal `glob` for `epic-*` (one literal `*` segment).
pub fn glob_simple(patron: &Path) -> Option<Vec<PathBuf>> {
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
