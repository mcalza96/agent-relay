//! Tool checkout root (RUST-94).
//!
//! Replaces `enrutador::raiz_repo`: the old anchor
//! (`scripts/cli/relay.py`) is deleted with the cut, so the root is the
//! first ancestor of the canonical executable ([`exe_real`], never the
//! symlink path) or the cwd holding the checkout
//! markers (`crates/relay-cli` in a dev checkout, `SKILL.md` plus
//! `bin/relay` in an installed skill). `RELAY_REPO` still pins it
//! (only tests).

use relay_core::entorno::exe_real;
use std::path::{Path, PathBuf};

/// Root-not-found message, single-sourced for every caller of
/// [`raiz_repo`]: it names the real markers (an installed skill carries
/// `SKILL.md` + `bin/relay`; a dev checkout `crates/relay-cli`) and the
/// `RELAY_REPO` pin, never the deleted `scripts/cli/relay.py` anchor.
pub const ROOT_NOT_FOUND: &str = "no se encontró la raíz de agent-relay \
    (SKILL.md + bin/relay en la skill instalada o crates/relay-cli en un \
    checkout; RELAY_REPO lo fija)";

/// Dev-checkout marker only (not an installed skill): a binary built
/// inside the tree must never be an update target.
pub(crate) fn es_checkout_dev(dir: &Path) -> bool {
    dir.join("crates").join("relay-cli").is_dir()
}

/// Marker of a tool checkout: dev tree or installed skill.
fn es_raiz(dir: &Path) -> bool {
    if es_checkout_dev(dir) {
        return true;
    }
    dir.join("SKILL.md").is_file()
        && (dir.join("bin").join("relay").is_file() || dir.join("adapters").is_dir())
}

/// Pinned root, or `None` when it names no checkout.
fn fija() -> Option<PathBuf> {
    let base = std::env::var("RELAY_REPO").ok().filter(|v| !v.is_empty())?;
    let base = PathBuf::from(base);
    if es_raiz(&base) {
        Some(base)
    } else {
        None
    }
}

fn subir(punto: PathBuf) -> Option<PathBuf> {
    let mut base: Option<&Path> = Some(&punto);
    while let Some(dir) = base {
        if es_raiz(dir) {
            return Some(dir.to_path_buf());
        }
        base = dir.parent();
    }
    None
}

/// Tool checkout root, or `None` outside one.
pub fn raiz_repo() -> Option<PathBuf> {
    if let Some(fija) = fija() {
        return Some(fija);
    }
    let mut puntos: Vec<PathBuf> = Vec::new();
    if let Some(exe) = exe_real() {
        puntos.push(exe);
    }
    if let Ok(cwd) = std::env::current_dir() {
        puntos.push(cwd);
    }
    puntos.into_iter().find_map(subir)
}
