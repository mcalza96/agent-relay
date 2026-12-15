//! Portable file primitives (WIN-ARCHIVOS): the single owner of
//! inter-process file locks, machine temp roots, links and the executable
//! bit. Portable `std` only (`File::lock` works through `LockFileEx` on
//! Windows); every `cfg` in the workspace for these four lives here, so no
//! caller names the OS it runs on.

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

/// Free GB on the volume of `ruta`; infinite when it cannot be read
/// (fail-open: an unreadable disk never blocks or alarms). Unix reads
/// `statvfs` through `libc` (kept out of `nix` so the process lock stays
/// process-only); Windows reads `GetDiskFreeSpaceExW`.
#[must_use]
pub fn espacio_libre_gb(ruta: &Path) -> f64 {
    #[cfg(unix)]
    {
        espacio_libre_gb_unix(ruta)
    }
    #[cfg(windows)]
    {
        espacio_libre_gb_windows(ruta)
    }
}

/// The unix half of [`espacio_libre_gb`]: `f_bavail` blocks times the
/// fragment size, exactly the old `nix::statvfs` formula.
#[cfg(unix)]
#[allow(unsafe_code)]
fn espacio_libre_gb_unix(ruta: &Path) -> f64 {
    use std::ffi::CString;
    use std::mem::MaybeUninit;
    let Ok(camino) = CString::new(ruta.as_os_str().as_encoded_bytes()) else {
        return f64::INFINITY;
    };
    let mut datos = MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `datos` is a valid out-pointer for `statvfs`, read only on
    // success; `camino` is a live NUL-terminated path.
    let ok = unsafe { libc::statvfs(camino.as_ptr(), datos.as_mut_ptr()) };
    if ok != 0 {
        return f64::INFINITY;
    }
    let datos = unsafe { datos.assume_init() };
    datos.f_bavail as f64 * datos.f_frsize as f64 / 1_000_000_000.0
}

/// The Windows half of [`espacio_libre_gb`].
#[cfg(windows)]
#[allow(unsafe_code)]
fn espacio_libre_gb_windows(ruta: &Path) -> f64 {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let ancha: Vec<u16> = ruta.as_os_str().encode_wide().chain([0]).collect();
    let mut libres: u64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            ancha.as_ptr(),
            &mut libres as *mut u64,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        f64::INFINITY
    } else {
        libres as f64 / 1_000_000_000.0
    }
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
