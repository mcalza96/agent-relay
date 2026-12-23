//! ROTAR-ARCHIVOS-RELAY: the single rotation primitive for relay's
//! append-only logs. A log `<file>` keeps one rotated generation,
//! `<file>.1`: when the live file reaches the size cap, or when the live
//! file has been growing longer than the age cap, it is renamed over
//! `<file>.1` and the next append starts a fresh `<file>`. Disk use stays
//! under twice the size cap; a reader that needs an older window reads the
//! rotated file too ([`read_since`]).
//!
//! The age of the live file is the modification time of `<file>.1` (the
//! moment the previous generation stopped growing), so the check needs two
//! `stat` calls and no parsing. Without a rotated file only the size cap
//! applies. Concurrent writers serialize the rotation on `<file>.rotate.lock`
//! and re-check under it, so two of them never rotate twice in a row and
//! overwrite a full generation with a near-empty one.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// When a live log rotates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rotation {
    /// Rotate once the live file holds at least this many bytes.
    pub max_bytes: u64,
    /// Rotate once the live file has been growing this long.
    pub max_age: Duration,
}

/// The logs of a mailbox folder (`.wakes.log`, `.vigilante-turnos.log`,
/// `.bloqueos.log`, `.turn-end.log`). Their readers look a message or a
/// session up by id, and a message lives as long as it stays unread, so
/// only size rotates them: a quiet project keeps its whole history.
/// 8 MB holds more than a week of the busiest one (`.wakes.log`, under
/// 1 MB on its worst day of wake decisions, measured 2026-12-23).
pub const MAILBOX_LOG: Rotation = Rotation {
    max_bytes: 8 * 1024 * 1024,
    max_age: Duration::MAX,
};

/// The rotated generation of `path`: `<file>.1`, next to it.
#[must_use]
pub fn rotated(path: &Path) -> PathBuf {
    suffixed(path, ".1")
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// Whether the live file at `path` is due for rotation at `now`.
fn due(path: &Path, policy: &Rotation, now: SystemTime) -> bool {
    let Ok(live) = std::fs::metadata(path) else {
        return false;
    };
    if live.len() == 0 {
        return false;
    }
    if live.len() >= policy.max_bytes {
        return true;
    }
    std::fs::metadata(rotated(path))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|since| now.duration_since(since).ok())
        .is_some_and(|age| age >= policy.max_age)
}

/// Rotates `path` into [`rotated`] when the policy says so. Returns whether
/// this call rotated. A rotation another process is doing right now is
/// left to it (`Ok(false)`).
pub fn rotate_if_due(path: &Path, policy: &Rotation) -> io::Result<bool> {
    if !due(path, policy, SystemTime::now()) {
        return Ok(false);
    }
    let Ok(_lock) = crate::fs::try_lock_path(&suffixed(path, ".rotate.lock")) else {
        return Ok(false);
    };
    // Another writer may have rotated between the first check and the lock.
    if !due(path, policy, SystemTime::now()) {
        return Ok(false);
    }
    crate::fs::rename(path, &rotated(path))?;
    Ok(true)
}

/// Appends `line` plus a newline to the log at `path`, rotating it first
/// when due. A failed rotation never loses the line: it is still appended
/// to the live file. Line and newline go in one write, so concurrent
/// appenders never split each other's lines.
pub fn append_line(path: &Path, line: &str, policy: &Rotation) -> io::Result<()> {
    let _ = rotate_if_due(path, policy);
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(format!("{line}\n").as_bytes())
}

/// The log at `path` for a window that starts at `since`, oldest line
/// first: the rotated generation when it was still written at or after
/// `since`, then the live file. `NotFound` only when neither exists. A
/// rotation that lands between the two reads restarts them: the lines it
/// moved would otherwise be in neither text.
pub fn read_since(path: &Path, since: SystemTime) -> io::Result<String> {
    let old = rotated(path);
    let written = || std::fs::metadata(&old).and_then(|m| m.modified()).ok();
    let (mut text, live) = loop {
        let last = written();
        let text = if last.is_some_and(|last| last >= since) {
            read_lossy(&old).unwrap_or_default()
        } else {
            String::new()
        };
        let live = read_lossy(path);
        if written() == last {
            break (text, live);
        }
    };
    match live {
        Ok(live) => {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&live);
            Ok(text)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound && old.exists() => Ok(text),
        Err(e) => Err(e),
    }
}

/// The text of `path`; a byte that is not UTF-8 costs that character, never
/// the whole generation.
fn read_lossy(path: &Path) -> io::Result<String> {
    Ok(String::from_utf8_lossy(&std::fs::read(path)?).into_owned())
}

/// Both generations of the log at `path`, `""` when it was never written.
#[must_use]
pub fn read_all(path: &Path) -> String {
    read_since(path, SystemTime::UNIX_EPOCH).unwrap_or_default()
}

/// [`read_since`] for a window start in epoch seconds.
pub fn read_since_epoch(path: &Path, since_s: i64) -> io::Result<String> {
    let since = SystemTime::UNIX_EPOCH + Duration::from_secs(u64::try_from(since_s).unwrap_or(0));
    read_since(path, since)
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    const SMALL: Rotation = Rotation {
        max_bytes: 64,
        max_age: Duration::from_secs(7 * 86_400),
    };

    fn lines(path: &Path) -> Vec<String> {
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn the_log_rotates_once_it_passes_the_size_cap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("log.jsonl");
        for i in 0..10 {
            append_line(&log, &format!("line-{i:02}-padding"), &SMALL).expect("append");
        }
        // 16 bytes per line: the cap (64) is reached after 4 lines, so the
        // live file rotates before lines 4 and 8.
        assert_eq!(
            lines(&rotated(&log)),
            [
                "line-04-padding",
                "line-05-padding",
                "line-06-padding",
                "line-07-padding"
            ]
        );
        assert_eq!(lines(&log), ["line-08-padding", "line-09-padding"]);
        assert!(std::fs::metadata(&log).expect("live").len() < SMALL.max_bytes);
    }

    #[test]
    fn under_the_caps_nothing_rotates() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("log.jsonl");
        append_line(&log, "a", &SMALL).expect("append");
        append_line(&log, "b", &SMALL).expect("append");
        assert!(!rotated(&log).exists());
        assert_eq!(lines(&log), ["a", "b"]);
    }

    #[test]
    fn the_log_rotates_once_the_live_generation_is_older_than_the_age_cap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("log.jsonl");
        std::fs::write(rotated(&log), "old\n").expect("rotated");
        std::fs::write(&log, "live\n").expect("live");
        let eight_days = SystemTime::now() - Duration::from_secs(8 * 86_400);
        crate::fs::set_modified(&rotated(&log), eight_days).expect("mtime");
        append_line(&log, "new", &SMALL).expect("append");
        assert_eq!(lines(&rotated(&log)), ["live"]);
        assert_eq!(lines(&log), ["new"]);
    }

    #[test]
    fn a_second_check_right_after_a_rotation_keeps_the_generation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("log.jsonl");
        std::fs::write(&log, "x".repeat(100)).expect("live");
        assert!(rotate_if_due(&log, &SMALL).expect("rotate"));
        std::fs::write(&log, "y\n").expect("fresh");
        assert!(!rotate_if_due(&log, &SMALL).expect("second"));
        assert_eq!(
            std::fs::read_to_string(rotated(&log)).expect("kept").len(),
            100
        );
    }

    #[test]
    fn a_window_reads_the_rotated_generation_only_when_it_reaches_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("log.jsonl");
        std::fs::write(rotated(&log), "old").expect("rotated");
        std::fs::write(&log, "new\n").expect("live");
        let written = SystemTime::now() - Duration::from_secs(3 * 86_400);
        crate::fs::set_modified(&rotated(&log), written).expect("mtime");
        let week = SystemTime::now() - Duration::from_secs(7 * 86_400);
        assert_eq!(read_since(&log, week).expect("week"), "old\nnew\n");
        let day = SystemTime::now() - Duration::from_secs(86_400);
        assert_eq!(read_since(&log, day).expect("day"), "new\n");
        std::fs::remove_file(&log).expect("rm live");
        assert_eq!(read_since(&log, week).expect("only rotated"), "old");
        std::fs::remove_file(rotated(&log)).expect("rm rotated");
        assert_eq!(
            read_since(&log, week).expect_err("none").kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn a_window_across_the_cut_loses_no_line_not_even_a_broken_one() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("log.jsonl");
        std::fs::write(
            &log,
            b"torn \xff byte, padded well past the 64 bytes of the cap of this policy\n",
        )
        .expect("live");
        append_line(&log, "after", &SMALL).expect("append");
        assert_eq!(lines(&log), ["after"]);
        let text = read_all(&log);
        assert_eq!(text.lines().count(), 2, "{text}");
        assert!(
            text.starts_with("torn ") && text.ends_with("\nafter\n"),
            "{text}"
        );
        assert_eq!(read_all(&dir.path().join("never")), "");
    }

    #[test]
    fn concurrent_writers_rotate_once_and_keep_every_line() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("log.jsonl");
        let full = "x".repeat(100);
        std::fs::write(&log, format!("{full}\n")).expect("live");
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|s| {
            for i in 0..8 {
                let (log, start) = (&log, &start);
                s.spawn(move || {
                    start.wait();
                    append_line(log, &format!("w{i}"), &SMALL).expect("append");
                });
            }
        });
        // A second rotation would have dropped the full generation.
        assert_eq!(lines(&rotated(&log))[0], full);
        let mut all: Vec<String> = read_all(&log).lines().map(str::to_string).collect();
        all.sort();
        let mut want: Vec<String> = (0..8).map(|i| format!("w{i}")).collect();
        want.push(full);
        assert_eq!(all, want);
    }
}
