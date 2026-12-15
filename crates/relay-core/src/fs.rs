//! Portable file primitives (WIN-ARCHIVOS): the single owner of
//! inter-process file locks, machine temp roots, links, the executable
//! bit, and home/root spellings. Portable `std` only (`File::lock` works
//! through `LockFileEx` on Windows); every `cfg` in the workspace for
//! these four lives here, so no caller names the OS it runs on. Path
//! spellings below are `cfg`-free string rewrites on purpose: a hook must
//! recognize `%USERPROFILE%` and `C:\` even when it runs on Unix (tests)
//! and `~`/`$HOME` when it runs on Windows.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

/// Blocking exclusive lock on an open file; the caller keeps owning `file`,
/// so the lock lasts until `file` drops or [`release`] runs.
pub fn acquire(file: &File) -> io::Result<()> {
    file.lock()
}

/// Non-blocking exclusive lock on an open file: `Ok` means this process
/// holds it, `Err` means another process holds it (or IO failed, same as
/// the old `.ok()?` call shapes: busy either way).
pub fn try_acquire(file: &File) -> io::Result<()> {
    file.try_lock().map_err(|e| e.into())
}

/// Releases a lock taken with [`acquire`] or [`try_acquire`].
pub fn release(file: &File) -> io::Result<()> {
    file.unlock()
}

/// Machine temp roots, deduplicated by canonical path: `TMPDIR`/`TEMP` plus
/// the well-known Unix spots macOS firmlinks resolve to. Callers scan every
/// entry instead of naming `/tmp`.
#[must_use]
pub fn temp_roots() -> Vec<PathBuf> {
    let mut out = vec![std::env::temp_dir()];
    #[cfg(unix)]
    {
        out.push(PathBuf::from("/tmp"));
    }
    #[cfg(target_os = "macos")]
    {
        out.push(PathBuf::from("/private/tmp"));
    }
    let mut seen = Vec::new();
    for root in out {
        let key = std::fs::canonicalize(&root).unwrap_or(root);
        if !seen.contains(&key) {
            seen.push(key);
        }
    }
    seen
}

/// Short temp dir for path-length-sensitive trees (gate worktrees quote
/// their paths in warnings). `/tmp` on Unix, `temp_dir` elsewhere: the one
/// `/tmp` literal left in production lives here.
#[must_use]
pub fn short_temp_dir() -> PathBuf {
    #[cfg(unix)]
    {
        PathBuf::from("/tmp")
    }
    #[cfg(not(unix))]
    {
        std::env::temp_dir()
    }
}

/// Resolves the macOS firmlink aliases (`/tmp`, `/var`, `/etc` spell the
/// same tree as `/private/...`); identity on Windows, where no alias
/// exists. Pure string rewrite, no IO: resolving another process's cwd is
/// exactly what must not touch other apps' data.
#[must_use]
pub fn resolve_alias(ruta: &str) -> String {
    #[cfg(windows)]
    {
        ruta.to_string()
    }
    #[cfg(not(windows))]
    {
        for alias in ["/tmp", "/var", "/etc"] {
            if ruta == alias || ruta.starts_with(&format!("{alias}/")) {
                return format!("/private{ruta}");
            }
        }
        ruta.to_string()
    }
}

/// Creates `dst` pointing at `src` (the ticket's `enlazar`): a symlink on
/// Unix; on Windows a plain copy (file) or recursive copy (dir), since
/// junctions need no extra dependency to stay honest about. Fails when `dst`
/// exists, like `symlink`: callers stage a temp name and rename over.
pub fn enlazar(src: &Path, dst: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(src, dst)
    }
    #[cfg(windows)]
    {
        if std::fs::metadata(src).map(|m| m.is_dir()).unwrap_or(false) {
            copy_dir(src, dst)
        } else {
            std::fs::copy(src, dst).map(|_| ())
        }
    }
}

#[cfg(windows)]
fn copy_dir(src: &Path, dst: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let to = dst.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_dir(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

/// Marks `path` executable (`0o755` on Unix; a no-op where the bit does
/// not exist). Returns `Ok` on Windows so callers stay branch-free.
pub fn make_executable(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

/// True when `path` is runnable: executable bit on Unix, plain existence
/// elsewhere (no bit to read).
#[must_use]
pub fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.is_file() && std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Portable home directory: `HOME`, then `USERPROFILE`, then
/// `HOMEDRIVE`/`HOMEPATH` (the Windows spellings of the same place).
/// No `cfg`: every platform reads the same variables, so `~` and `$HOME`
/// resolve to the same directory on Windows and Unix.
#[must_use]
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .filter(|h| !h.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| {
            let drive = std::env::var_os("HOMEDRIVE");
            let path = std::env::var_os("HOMEPATH");
            match (drive, path) {
                (Some(drive), Some(path)) if !drive.is_empty() && !path.is_empty() => {
                    let mut home = drive;
                    home.push(path);
                    Some(PathBuf::from(home))
                }
                _ => None,
            }
        })
}

/// Separators as one spelling: backslashes become slashes, so `C:\Users`
/// and `C:/Users` compare equal without naming the OS.
#[must_use]
pub fn slash_path(text: &str) -> String {
    text.replace('\\', "/")
}

/// True for filesystem roots in either spelling: `/`, `\`, and drive
/// roots like `C:`, `C:\`, `C:/` (drive letter case-insensitive).
#[must_use]
pub fn is_filesystem_root(text: &str) -> bool {
    let path = slash_path(text);
    if path == "/" {
        return true;
    }
    let bytes = path.as_bytes();
    if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return true;
    }
    bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/'
}

/// Tail after a leading home reference (`~`, `~/x`, `$HOME`, `${HOME}`,
/// `%USERPROFILE%`, with either separator after it): `Some("")` for the
/// bare root, `None` when the text names no home root (`~other` is another
/// user's home and stays unresolved). Single quotes stop the `$` forms;
/// any quoting or escape stops `~` (quotes stop tilde expansion in every
/// shell); only an escape stops the `%` form (as in `cmd.exe`).
fn home_tail(text: &str, single_quoted: bool, quoted: bool, escaped: bool) -> Option<&str> {
    if escaped {
        return None;
    }
    if !quoted {
        if let Some(tail) = text.strip_prefix('~') {
            return check_tail(tail);
        }
    }
    if !single_quoted {
        if let Some(tail) = text
            .strip_prefix("${HOME}")
            .or_else(|| text.strip_prefix("$HOME"))
        {
            return check_tail(tail);
        }
    }
    let rest = text.strip_prefix('%')?;
    let end = rest.find('%')?;
    let (name, tail) = rest.split_at(end);
    if !name.eq_ignore_ascii_case("USERPROFILE") {
        return None;
    }
    check_tail(&tail[1..])
}

/// A home-reference tail is empty (the root itself) or starts with a
/// separator in either spelling; anything else (`~other`, `$HOMEx`) names
/// something else entirely.
fn check_tail(tail: &str) -> Option<&str> {
    if tail.is_empty() || tail.starts_with('/') || tail.starts_with('\\') {
        Some(tail)
    } else {
        None
    }
}

/// True when `text` spells a home root without needing its value (`~`,
/// `$HOME`, `${HOME}`, `%USERPROFILE%`, bare or with a trailing path).
/// The hook blocks on the spelling alone when the home value is unknown.
#[must_use]
pub fn is_home_spelling(text: &str, single_quoted: bool, quoted: bool, escaped: bool) -> bool {
    home_tail(text, single_quoted, quoted, escaped).is_some()
}

/// Expands a leading home reference against `home`, returning the joined
/// path with slashes (`None` when the text names no home root or `home`
/// is empty: the caller then falls back to [`is_home_spelling`]).
#[must_use]
pub fn expand_home_ref(
    text: &str,
    home: &str,
    single_quoted: bool,
    quoted: bool,
    escaped: bool,
) -> Option<String> {
    let tail = home_tail(text, single_quoted, quoted, escaped)?;
    let home = slash_path(home.trim_end_matches(['/', '\\']));
    if home.is_empty() {
        return None;
    }
    if tail.is_empty() {
        return Some(home);
    }
    Some(format!("{home}{}", slash_path(tail)))
}
