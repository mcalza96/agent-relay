//! Temporary timing helper (TARGET-SIN-RUTAS-AJENAS measurement only).
#![allow(clippy::unwrap_used)]
use std::path::PathBuf;

#[test]
fn zz_sanitize_copy_target() {
    let path = PathBuf::from(std::env::var("RECYCLED_TARGET_PATH").unwrap());
    let removed = relay_gate::tree::sanitize_recycled_target(&path);
    eprintln!("zz_sanitized_paths={}", removed.len());
    assert!(!removed.is_empty(), "expected foreign state to drop");
}
