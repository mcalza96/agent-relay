//! Path helpers: normalization, relativization, gestion lookup and glob.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

/// `receipt_contract.ruta_normal` + relativization against the repo.
pub fn ruta_relativa(ruta: &str, repo: &Path) -> String {
    let limpia = ruta_normal(ruta);
    if !limpia.starts_with('/') {
        return limpia;
    }
    if !repo.as_os_str().is_empty() {
        // `os.path.realpath` on both sides: /var vs /private/var must not split them.
        let prefijo = realpath_parcial(&ruta_normal(&repo.to_string_lossy()));
        let real = realpath_parcial(&limpia);
        if real == prefijo {
            return String::new();
        }
        if let Some(resto) = real.strip_prefix(&format!("{prefijo}/")) {
            return resto.to_string();
        }
    }
    limpia.trim_start_matches('/').to_string()
}

/// `os.path.realpath` for a path whose tail may not exist: the longest
/// existing ancestor is canonicalized and the rest appended as is.
fn realpath_parcial(ruta: &str) -> String {
    let mut base = PathBuf::from(ruta);
    let mut cola: Vec<String> = Vec::new();
    loop {
        if let Ok(real) = std::fs::canonicalize(&base) {
            let mut out = real.to_string_lossy().into_owned();
            for parte in cola.iter().rev() {
                out.push('/');
                out.push_str(parte);
            }
            return out;
        }
        let Some(nombre) = base.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return ruta.to_string();
        };
        cola.push(nombre);
        if !base.pop() {
            return ruta.to_string();
        }
    }
}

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

/// Repo registered for this gestion, or empty (absolute paths then lstrip).
pub(crate) fn repo_de(gestion: &Path, casa: Option<&Path>) -> PathBuf {
    let real = realpath(gestion);
    for (repo, g) in crate::contexto::proyectos_registrados(casa) {
        if realpath(Path::new(&g)) == real {
            return PathBuf::from(repo);
        }
    }
    PathBuf::new()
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
