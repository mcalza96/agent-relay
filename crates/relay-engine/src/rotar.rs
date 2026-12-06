//! Log rotation with a size cap (RUST-53B).
//!
//! Ports `scripts/sweep/log_rotate.py`: copy the live log to `.1` and
//! truncate the live file in place once it passes the cap, and move the
//! dead logs (no writer left) to `archivo/` once, tracked by a marker file
//! per root.
//!
//! Never rename: truncating in place keeps the inode, so a descriptor the
//! launcher opened in append mode keeps landing on the live file, never on
//! the copy.

use std::path::Path;

/// Live background log, under `<home>/Library/Logs`.
pub const LIVE_LOG: &str = "relay-fondo.log";

/// Default cap: 10 MiB, the machine constant from `log_rotate.py`.
pub const DEFAULT_CAP: u64 = 10 * 1024 * 1024;

/// Logs with no writer left, moved to `archivo/` next to each of them.
pub const DEAD_LOGS: &[&str] = &["gate-worker.log", "post-merge.log", "agent-relay-sweep.log"];

/// Marker freezing the one-time move: a reappeared name is not moved again.
pub const DEAD_MARK: &str = ".logs-muertos-movidos";

/// What can fail in this library (`thiserror`, no `anyhow`).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The live log could not be read, copied or truncated.
    #[error("rotate {path}: {detalle}")]
    Rotate {
        /// Live log that was being rotated.
        path: String,
        /// What the filesystem refused.
        detalle: String,
    },
}

fn fail(path: &Path, err: std::io::Error) -> Error {
    Error::Rotate {
        path: path.display().to_string(),
        detalle: err.to_string(),
    }
}

/// Copy the live log to `<live>.1` and truncate it when it passes `cap`.
///
/// Returns whether it rotated. Missing or small files are left alone;
/// append-mode descriptors keep writing to the live file either way.
pub fn rotate(live: &Path, cap: u64) -> Result<bool, Error> {
    let size = std::fs::metadata(live)
        .map(|m| m.len())
        .map_err(|e| fail(live, e))?;
    if size <= cap {
        return Ok(false);
    }
    let copy = live.with_extension("log.1");
    std::fs::copy(live, &copy).map_err(|e| fail(live, e))?;
    std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(live)
        .map_err(|e| fail(live, e))?;
    Ok(true)
}

/// Move the dead logs of each root to its `archivo/` once.
///
/// Roots with the marker file are skipped; the marker is always rewritten
/// with what moved (possibly nothing), so a later pass never retries.
pub fn move_dead(roots: &[&Path], marker: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for root in roots {
        if root.join(marker).exists() {
            continue;
        }
        let mut moved: Vec<&str> = Vec::new();
        for name in DEAD_LOGS {
            let from = root.join(name);
            if !from.is_file() {
                continue;
            }
            let to_dir = root.join("archivo");
            if std::fs::create_dir_all(&to_dir).is_err() {
                continue;
            }
            if std::fs::rename(&from, to_dir.join(name)).is_ok() {
                moved.push(name);
            }
        }
        let _ = std::fs::write(root.join(marker), format!("{}\n", moved.join("\n")));
        if !moved.is_empty() {
            lines.push(format!(
                "dead logs: {} -> {}/archivo",
                moved.join(", "),
                root.display()
            ));
        }
    }
    lines
}
