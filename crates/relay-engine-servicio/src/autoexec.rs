//! Self-update on binary change (RUST-50, family M).
//!
//! The daemon hashes its own binary when it starts and keeps that hash in
//! memory; on every tick it hashes the installed file again and re-execs
//! when they differ, so the running code is always the installed one.
//! No shared state file: on 2026-12-14 another process consumed the change
//! in a shared `huella.json` and the live motor kept running the old code.

use sha2::{Digest, Sha256};
use std::path::Path;

/// SHA-256 of a file, hex; `None` unreadable.
#[must_use]
pub fn hash_de(camino: &Path) -> Option<String> {
    let bytes = std::fs::read(camino).ok()?;
    let mut hex = String::with_capacity(64);
    for b in Sha256::digest(&bytes) {
        hex.push_str(&format!("{b:02x}"));
    }
    Some(hex)
}

/// Whether the binary installed at `exe` differs from `propio`, the hash
/// this process took of itself at start. Unreadable → keep going.
#[must_use]
pub fn debe_autoexec(exe: &Path, propio: &str) -> bool {
    // An empty `propio` means the start-of-process hash could not be
    // read: unreadable keeps going, never reads as "changed".
    !propio.is_empty() && hash_de(exe).is_some_and(|sha| sha != propio)
}
