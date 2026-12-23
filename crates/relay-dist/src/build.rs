//! The commit a release package describes: its version, and the refusal of
//! a dirty tree. The package itself is [`super::paquete`].

use relay_git::Git;
use std::path::Path;
use thiserror::Error;

/// What can fail while preparing, listing or writing the package.
#[derive(Debug, Error)]
pub enum Error {
    /// Not a checkout, or git refused an inspection.
    #[error("build: {detalle}")]
    Git {
        /// Human detail (same words as the Python it replaces).
        detalle: String,
    },
    /// A filesystem step failed.
    #[error("build {paso}: {detalle}")]
    Fs {
        /// Step being performed (`package`).
        paso: &'static str,
        /// OS detail.
        detalle: String,
    },
}

pub(crate) fn git_falla(git: relay_git::Error) -> Error {
    Error::Git {
        detalle: git.to_string(),
    }
}

/// Short version plus full head of the exact commit being packaged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// `rev-parse --short HEAD`.
    pub corta: String,
    /// Full `HEAD`.
    pub larga: String,
}

/// Checks the exact commit is packaged, failing on a dirty tree.
///
/// Mirrors `build.prepara`: the version comes from the commit, never from a
/// hand number, and a dirty tree is refused (the binary must describe
/// exactly one commit).
pub fn prepara(git: &impl Git, repo: &Path) -> Result<Version, Error> {
    if !repo.join("Cargo.toml").is_file()
        && !repo.join(".agent-relay").join("proyecto.toml").is_file()
    {
        return Err(Error::Git {
            detalle: format!(
                "{} no es el checkout (falta Cargo.toml o .agent-relay/proyecto.toml)",
                repo.display()
            ),
        });
    }
    let sucio = git
        .correr(repo, &["status", "--porcelain", "--untracked-files=no"])
        .map_err(git_falla)?;
    if !sucio.trim().is_empty() {
        return Err(Error::Git {
            detalle: format!(
                "árbol sucio en {}: commitea antes de construir",
                repo.display()
            ),
        });
    }
    let corta = git
        .correr(repo, &["rev-parse", "--short", "HEAD"])
        .map_err(git_falla)?;
    let larga = git
        .correr(repo, &["rev-parse", "HEAD"])
        .map_err(git_falla)?;
    Ok(Version {
        corta: corta.lines().next().unwrap_or("").to_string(),
        larga: larga.lines().next().unwrap_or("").to_string(),
    })
}
