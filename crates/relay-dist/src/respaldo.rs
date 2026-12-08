//! Adapter fallback for `dist build` (RUST-92-DIST, R2).
//!
//! Parity with `build.vuelca_commit`: a repo that only committed `scripts/`
//! still yields a closed `relay.pyz`, taking `adapters/` from the checkout
//! that runs the build (`respaldo`). Without the fallback the package
//! misses every harness port and the app dies at startup (`roles`
//! rejects the configured harness as unknown), which is exactly what
//! `test_e2e_cableado_y_puerta` caught.
//!
//! Fallback bytes always come from the commit (`git show HEAD:<ruta>`),
//! never from the fallback worktree: the building checkout may be dirty
//! while the package must describe exactly one commit. `Git::correr`
//! returns trimmed text, so file-edge whitespace is not preserved;
//! interpreter-identical for the `.py` sources it carries.

use relay_git::Git;
use std::path::{Path, PathBuf};

/// Checkout that owns the packaged `adapters/`: `repo` when it carries
/// them, else the building checkout (`respaldo`), else none.
#[must_use]
pub fn fuente(repo: &Path, respaldo: Option<&Path>) -> Option<PathBuf> {
    if repo.join("adapters").is_dir() {
        return Some(repo.to_path_buf());
    }
    let base = respaldo?;
    if base.join("adapters").is_dir() {
        return Some(base.to_path_buf());
    }
    None
}

/// Packaged `adapters/` entries of one checkout (`git ls-files` + filter).
fn listar_adapters(git: &impl Git, checkout: &Path) -> Result<Vec<String>, super::build::Error> {
    let crudo = git
        .correr(checkout, &["ls-files"])
        .map_err(super::build::git_falla)?;
    Ok(crudo
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("adapters/") && super::build::es_empaquetable(l))
        .map(str::to_string)
        .collect())
}

/// Exact-commit bytes of one fallback file (`git show HEAD:<ruta>`).
pub fn mostrar(
    git: &impl Git,
    checkout: &Path,
    ruta: &str,
) -> Result<Vec<u8>, super::build::Error> {
    let texto = git
        .correr(checkout, &["show", &format!("HEAD:{ruta}")])
        .map_err(super::build::git_falla)?;
    Ok(texto.into_bytes())
}

/// Repo-relative packaged paths, sorted, with the adapter fallback applied:
/// `repo` without `adapters/` takes them from `respaldo` (the checkout
/// running the build), like `construye`. `None` keeps the old strict
/// behavior (adapter-less package) for callers with no checkout at hand.
pub fn listar_con_respaldo(
    git: &impl Git,
    repo: &Path,
    respaldo: Option<&Path>,
) -> Result<Vec<String>, super::build::Error> {
    let fuente = fuente(repo, respaldo);
    let rutas: Vec<String> = super::build::listar(git, repo)?
        .into_iter()
        .filter(|r| !r.starts_with("adapters/") || fuente.as_deref() == Some(repo))
        .collect();
    let mut rutas = rutas;
    if let Some(origen) = &fuente {
        if origen.as_path() != repo {
            rutas.extend(listar_adapters(git, origen)?);
        }
    }
    rutas.sort();
    rutas.dedup();
    Ok(rutas)
}
