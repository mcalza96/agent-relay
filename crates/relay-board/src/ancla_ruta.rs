//! Path and config resolution for the focus anchor (RUST-ANCLA).
//!
//! Native port of the `core/roles.py::_raiz` walk, `core/config.py` gestion
//! resolution, `board/focus.py::focus_dir` and `core/turn.py::raiz_pendientes`.
//! Pure composition lives in `super::ancla`; this module only answers
//! "which folder governs this path".

use std::path::{Component, Path, PathBuf};

use relay_core::entorno::Entorno;
use thiserror::Error;

/// Config file names, same order as `core/config.py::NOMBRES`.
pub const NOMBRES: [&str; 3] = [
    ".agent-relay/proyecto.toml",
    ".agent-relay/local.toml",
    ".scrum.toml",
];

/// Focus marker files.
pub const PROJECT: &str = "PROJECT.md";

/// What can go wrong resolving or reading the anchor. A broken focus file
/// (non-UTF-8) or a broken config aborts the command like the Python
/// traceback did (exit 1, message on stderr).
#[derive(Debug, Error)]
pub enum Error {
    /// A config file exists but does not parse.
    #[error("config: {0}")]
    Config(String),
    /// A focus file exists but is not UTF-8.
    #[error("foco no legible: {0}")]
    Foco(String),
}

/// Lexical absolute path (no IO, no symlink resolution: `os.path.abspath`).
#[must_use]
pub fn absoluta(cwd: &Path, ruta: &Path) -> PathBuf {
    let mut base = if ruta.is_absolute() {
        PathBuf::new()
    } else {
        cwd.to_path_buf()
    };
    for c in ruta.components() {
        match c {
            Component::Prefix(p) => base.push(p.as_os_str()),
            Component::RootDir => base.push(Component::RootDir),
            Component::CurDir => {}
            Component::ParentDir => {
                base.pop();
            }
            Component::Normal(p) => base.push(p),
        }
    }
    if base.as_os_str().is_empty() {
        PathBuf::from("/")
    } else {
        base
    }
}

/// `os.path.normpath` on an absolute path (lexical, no IO).
pub fn norma(ruta: &Path) -> PathBuf {
    absoluta(Path::new("/"), ruta)
}

/// First config name present under `dir`, like `receipt_contract.ruta`.
fn ruta_config(dir: &Path) -> Option<PathBuf> {
    NOMBRES.iter().map(|n| dir.join(n)).find(|p| p.is_file())
}

/// Ceiling of the config walk: the git toplevel holding `partida`, without
/// running git (`.git` is a dir or a worktree file). Never above the temp
/// dir, so a fixture never sees another session's config.
fn tope_raiz(partida: &Path) -> PathBuf {
    let temp = std::env::temp_dir();
    let mut nivel = partida.to_path_buf();
    loop {
        if nivel == temp {
            return nivel;
        }
        if nivel.join(".git").is_dir() || nivel.join(".git").is_file() {
            return nivel;
        }
        let superior = match nivel.parent() {
            Some(p) => p.to_path_buf(),
            None => return nivel,
        };
        if superior == nivel || superior == temp {
            return nivel;
        }
        nivel = superior;
    }
}

/// Directory whose config governs `base`, mirroring `core/roles.py::_raiz`.
#[must_use]
pub fn raiz_roles(base: &Path) -> PathBuf {
    let abs = norma(base);
    let partida = if abs.is_file() {
        abs.parent().map(Path::to_path_buf).unwrap_or(abs)
    } else {
        abs
    };
    let limite = tope_raiz(&partida);
    let mut nivel = partida.clone();
    loop {
        if ruta_config(&nivel).is_some() {
            return nivel;
        }
        if nivel == limite {
            break;
        }
        let superior = match nivel.parent() {
            Some(p) => p.to_path_buf(),
            None => break,
        };
        if superior == nivel {
            break;
        }
        nivel = superior;
    }
    partida
}

/// Owner mailbox declared by the config governing `base`, or the historic
/// one when nothing declares it (`core/roles.py::po`).
pub fn buzon_po(base: &Path) -> Result<String, Error> {
    let dir = raiz_roles(base);
    match relay_config::leer(&dir) {
        Ok(cfg) => Ok(relay_config::po_de(&cfg)),
        Err(e) => Err(Error::Config(e.to_string())),
    }
}

/// Whether `buzon` is a managed mailbox of the config governing `base`:
/// the PO or a declared role mailbox (`relay_config::roles::es_pm`).
pub fn es_pm(buzon: &str, base: &Path) -> Result<bool, Error> {
    let dir = raiz_roles(base);
    match relay_config::leer(&dir) {
        Ok(cfg) => Ok(relay_config::roles::es_pm(buzon, &cfg)),
        Err(e) => Err(Error::Config(e.to_string())),
    }
}

/// `gitdir:` target of a worktree `.git` file, resolved like the bridge.
fn gitdir_de(path: &Path, texto: &str) -> Option<PathBuf> {
    let resto = texto.strip_prefix("gitdir:")?.trim();
    let rel = Path::new(resto);
    Some(if rel.is_absolute() {
        rel.to_path_buf()
    } else {
        norma(&path.join(rel))
    })
}

/// `gestion` declared by the dev-worktree marker, if this is a worktree
/// created by this cycle (`core/worktree_marker.py::metadata`, minus the
/// motor validation bridge: an unreadable marker falls through).
fn gestion_marcador(path: &Path) -> Option<String> {
    let punto = path.join(".git");
    if !punto.is_file() {
        return None;
    }
    let texto = std::fs::read_to_string(&punto).ok()?;
    let gd = gitdir_de(path, texto.trim())?;
    let datos: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(gd.join("scrum-dev.json")).ok()?).ok()?;
    datos.get("gestion")?.as_str().map(str::to_string)
}

/// Config `gestion` key at `base` (`core/config.py::_from_file`).
fn gestion_declarada(base: &Path) -> Result<Option<String>, Error> {
    match relay_config::leer(base) {
        Ok(cfg) => Ok(cfg.gestion),
        Err(e) => Err(Error::Config(e.to_string())),
    }
}

/// Folder holding `epic-*/`, `focus/` and `inbox/` (`core/config.py`).
pub fn raiz_gestion(ent: &dyn Entorno, repo: &Path) -> Result<PathBuf, Error> {
    let base = norma(repo);
    let mut crudo = ent
        .var("AGENT_RELAY_GESTION")
        .filter(|v| !v.trim().is_empty())
        .or_else(|| ent.var("GESTION").filter(|v| !v.trim().is_empty()));
    if crudo.is_none() {
        let prueba = ent.var("AGENT_RELAY_TEST_REPO").unwrap_or_default();
        let gestion = ent.var("AGENT_RELAY_TEST_GESTION_DIR").unwrap_or_default();
        if !prueba.trim().is_empty() && !gestion.trim().is_empty() {
            let real = relay_core::fs::canonical(&base).unwrap_or_else(|_| base.clone());
            let real_prueba = relay_core::fs::canonical(Path::new(&prueba))
                .unwrap_or_else(|_| PathBuf::from(&prueba));
            if real == real_prueba {
                return Ok(norma(Path::new(&gestion)));
            }
        }
        if base.join(".git").is_file() {
            if let Some(g) = gestion_marcador(&base) {
                crudo = Some(g);
            }
        }
    }
    if crudo.is_none() {
        crudo = gestion_declarada(&base)?;
    }
    if crudo.is_none() {
        if let Some(gestion) = relay_config::gestion_del_checkout_principal(&base) {
            return Ok(gestion);
        }
    }
    match crudo {
        None => Ok(base),
        Some(g) if g == "." || g == "./" || g.is_empty() => Ok(base),
        Some(g) => {
            let rel = Path::new(&g);
            Ok(if rel.is_absolute() {
                norma(rel)
            } else {
                norma(&base.join(rel))
            })
        }
    }
}

/// The focus folder for `path` (`board/focus.py::focus_dir`).
pub fn focus_dir(ent: &dyn Entorno, path: &Path) -> Result<PathBuf, Error> {
    if path.join(PROJECT).is_file() {
        return Ok(path.to_path_buf());
    }
    let mut repo = norma(path);
    loop {
        if NOMBRES.iter().any(|n| repo.join(n).is_file()) {
            break;
        }
        match repo.parent() {
            Some(p) if p != repo => repo = p.to_path_buf(),
            _ => return Ok(path.to_path_buf()),
        }
        if repo.parent().is_none() {
            return Ok(path.to_path_buf());
        }
    }
    let gestion = raiz_gestion(ent, &repo)?;
    let found = gestion.join("focus");
    Ok(if found.is_dir() {
        found
    } else {
        path.to_path_buf()
    })
}

/// The `inbox` folder the anchor block reads (`core/turn.py`).
pub fn raiz_pendientes(ent: &dyn Entorno, proyecto: &Path) -> Result<PathBuf, Error> {
    let base = norma(proyecto);
    let mut cand = Some(base.clone());
    while let Some(dir) = cand {
        if NOMBRES.iter().any(|n| dir.join(n).is_file()) {
            return Ok(raiz_gestion(ent, &dir)?.join("inbox"));
        }
        cand = dir.parent().map(Path::to_path_buf);
    }
    Ok(raiz_gestion(ent, &base)?.join("inbox"))
}

/// A focus file, or `None` when missing/unreadable (never raises, like
/// `board/focus.py::read`). Non-UTF-8 is the one readable failure the
/// Python hook also choked on: it aborts the command.
pub fn leer(path: &Path) -> Result<Option<String>, Error> {
    match std::fs::read(path) {
        Err(_) => Ok(None),
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(t) => Ok(Some(t)),
            Err(_) => Err(Error::Foco(path.display().to_string())),
        },
    }
}
