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

/// Opens (creating it) the lock file at `path` with the access rights a
/// file lock needs on every platform: `LockFileEx` on Windows refuses a
/// handle without `GENERIC_READ` or `GENERIC_WRITE`, and an append-only
/// handle only carries `FILE_APPEND_DATA` (`Access is denied`, os error
/// 5). Never truncates: the file may name the live holder's pid.
pub fn open_lock(path: &Path) -> io::Result<File> {
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
}

/// [`open_lock`] plus a blocking exclusive lock; the returned file owns
/// the lock until it drops.
pub fn lock_path(path: &Path) -> io::Result<File> {
    let file = open_lock(path)?;
    acquire(&file)?;
    Ok(file)
}

/// [`lock_path`] without waiting: `Err(WouldBlock)` when another process
/// holds it.
pub fn try_lock_path(path: &Path) -> io::Result<File> {
    let file = open_lock(path)?;
    try_acquire(&file)?;
    Ok(file)
}

/// Locks a directory for a read-check-replace: Unix locks the directory
/// inode itself (stable while files inside it are renamed); Windows cannot
/// open or lock a directory, so it locks `<dir>/.relay.dir.lock`.
pub fn lock_dir(dir: &Path) -> io::Result<File> {
    #[cfg(unix)]
    {
        let file = File::open(dir)?;
        acquire(&file)?;
        Ok(file)
    }
    #[cfg(windows)]
    {
        lock_path(&dir.join(".relay.dir.lock"))
    }
}

/// `path` without the Windows verbatim prefix (`\\?\`), the form external
/// tools and printed messages can use; a no-op elsewhere.
#[must_use]
pub fn sin_verbatim(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let texto = path.to_string_lossy();
        if let Some(rest) = texto.strip_prefix(r"\\?\") {
            if let Some(unc) = rest.strip_prefix(r"UNC\") {
                return PathBuf::from(format!(r"\\{unc}"));
            }
            return PathBuf::from(rest);
        }
        path.to_path_buf()
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

/// The resolved absolute path, without the Windows verbatim prefix.
///
/// The identity of a path on every system: symlinks and junctions are
/// followed and Windows short names expanded (`RUNNER~1` →
/// `runneradmin`), which is how git answers, so two routes to one
/// directory compare equal. The `\\?\` prefix breaks external tools (git:
/// "Invalid argument"), so it never leaves here. Fails when the path does
/// not exist. To hand a user's path back as typed, use [`absolute_as_typed`].
pub fn canonical(path: &Path) -> io::Result<PathBuf> {
    std::fs::canonicalize(path).map(|resolved| sin_verbatim(&resolved))
}

/// The absolute path of an existing `path` for output, never for comparing.
///
/// Windows keeps the caller's spelling (short names and case included), so
/// the path a user typed does not come back different. Unix resolves it
/// like [`canonical`].
pub fn absolute_as_typed(path: &Path) -> io::Result<PathBuf> {
    #[cfg(windows)]
    {
        std::path::absolute(path).map(|absolute| sin_verbatim(&absolute))
    }
    #[cfg(not(windows))]
    {
        canonical(path)
    }
}

/// Whether two spellings name the same path: both through [`canonical`]
/// (the Windows verbatim prefix dropped), never as text. When either side
/// does not resolve, the verbatim-stripped spellings compare as-is.
#[must_use]
pub fn misma_ruta(a: &Path, b: &Path) -> bool {
    match (canonical(a), canonical(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => sin_verbatim(a) == sin_verbatim(b),
    }
}

/// Sets the modification time of `path`, file or directory.
///
/// Windows cannot open a directory without `FILE_FLAG_BACKUP_SEMANTICS`,
/// and `SetFileTime` needs a handle carrying `FILE_WRITE_ATTRIBUTES`; Unix
/// opens the path for reading and calls `futimens`. Fixtures that age a
/// tree call this instead of spelling the OS.
pub fn fijar_mtime(path: &Path, cuando: std::time::SystemTime) -> io::Result<()> {
    #[cfg(unix)]
    let archivo = File::open(path)?;
    #[cfg(windows)]
    let archivo = {
        use std::os::windows::fs::OpenOptionsExt;
        // Opens a directory instead of failing (CreateFileW would refuse it).
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        // The right `SetFileTime` checks on the handle.
        const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
        std::fs::OpenOptions::new()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?
    };
    archivo.set_modified(cuando)
}

/// `path` for an external tool's argv: the Windows verbatim prefix
/// (`\\?\`) dropped and separators spelled `/`. Git cannot create a
/// `\\?\` path ("Invalid argument") and reads a bare `C:\x` as a remote.
#[must_use]
pub fn ruta_externa(path: &Path) -> String {
    #[cfg(windows)]
    {
        sin_verbatim(path).to_string_lossy().replace('\\', "/")
    }
    #[cfg(not(windows))]
    {
        path.to_string_lossy().into_owned()
    }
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
        let key = canonical(&root).unwrap_or(root);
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
/// fragment size, exactly the old `statvfs` formula.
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
/// same tree as `/private/...`); identity elsewhere, where no alias
/// exists: on Linux the rewrite pointed at a tree that is not there and the
/// cleanup matched no process under `/tmp`. Pure string rewrite, no IO: resolving another process's cwd is
/// exactly what must not touch other apps' data.
#[must_use]
pub fn resolve_alias(ruta: &str) -> String {
    #[cfg(not(target_os = "macos"))]
    {
        ruta.to_string()
    }
    #[cfg(target_os = "macos")]
    {
        for alias in ["/tmp", "/var", "/etc"] {
            if ruta == alias || ruta.starts_with(&format!("{alias}/")) {
                return format!("/private{ruta}");
            }
        }
        ruta.to_string()
    }
}

/// Sets the modification time of `path`, file or directory.
///
/// Windows refuses `File::open` on a directory (`Access is denied`); the
/// handle there is opened with `FILE_FLAG_BACKUP_SEMANTICS` and
/// `FILE_WRITE_ATTRIBUTES`, the access `SetFileTime` needs. Unix opens a
/// directory like any file. One primitive, so no caller names the OS.
pub fn set_modified(path: &Path, time: std::time::SystemTime) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES,
        };
        let file = std::fs::OpenOptions::new()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;
        file.set_modified(time)
    }
    #[cfg(not(windows))]
    {
        File::open(path)?.set_modified(time)
    }
}

/// How long a Windows rename waits for a handle another
/// process still holds on the tree.
#[cfg(windows)]
const ESPERA_COMPARTIDA: std::time::Duration = std::time::Duration::from_secs(5);

/// Windows refusing a path someone still holds open: `ERROR_ACCESS_DENIED`
/// (a directory with an open child) or `ERROR_SHARING_VIOLATION`. The
/// handle closes soon (a reader of one file), so waiting wins the race.
#[cfg(windows)]
fn compartido(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(5 | 32))
}

/// Runs `op` again while Windows reports an open handle, up to
/// [`ESPERA_COMPARTIDA`] with growing pauses. Everywhere else, and for
/// every other error, it is one attempt: the retry exists for a mandatory
/// lock that Unix does not have.
fn reintentando<T>(mut op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    #[cfg(windows)]
    {
        let limite = std::time::Instant::now() + ESPERA_COMPARTIDA;
        let mut pausa = std::time::Duration::from_millis(1);
        loop {
            match op() {
                Err(e) if compartido(&e) && std::time::Instant::now() < limite => {
                    std::thread::sleep(pausa);
                    pausa = (pausa * 2).min(std::time::Duration::from_millis(100));
                }
                otro => return otro,
            }
        }
    }
    #[cfg(not(windows))]
    {
        op()
    }
}

/// [`std::fs::rename`] that waits out a handle still open on the tree:
/// Windows refuses to move a directory while a reader holds a file inside
/// it. The rename stays atomic when it lands; waiting only decides who
/// wins the race, never the visibility.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    reintentando(|| std::fs::rename(from, to))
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
            copy_tree(src, dst)
        } else {
            std::fs::copy(src, dst).map(|_| ())
        }
    }
}

/// Creates `dst` as a symbolic link to the directory `src`, so a link
/// keeps pointing at the name `src` will carry even before it exists
/// there. Unlike [`enlazar`] it never copies: a renamed install
/// repoints its links through this one.
pub fn enlazar_dir(src: &Path, dst: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(src, dst)
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_dir(src, dst)
    }
    #[cfg(not(any(unix, windows)))]
    {
        enlazar(src, dst)
    }
}

/// Recursive copy for Windows, where [`enlazar`] is a copy and
/// [`clone_dir_cow`] has no clone primitive: keeps file mtimes (cargo
/// compares them) and recreates symlinks. A directory's own mtime is not
/// carried (cargo fingerprints files).
#[cfg(windows)]
fn copy_tree(src: &Path, dst: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(src)?;
        if std::fs::metadata(src).is_ok_and(|m| m.is_dir()) {
            std::os::windows::fs::symlink_dir(&target, dst)
        } else {
            std::os::windows::fs::symlink_file(&target, dst)
        }
    } else if meta.is_dir() {
        std::fs::create_dir(dst)?;
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            copy_tree(&entry.path(), &dst.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(src, dst)?;
        set_modified(dst, meta.modified()?)
    }
}

/// Replaces `ruta` with `contenido` in one step: creates the parent,
/// writes a sibling temp file named after this process and write, renames
/// it over `ruta`, and removes the temp file when the write or the rename
/// fails. A reader sees the old file or the new one, never half of it; two
/// writers (processes or threads) never share a temp file.
pub fn write_atomic(ruta: &Path, contenido: impl AsRef<[u8]>) -> io::Result<()> {
    write_atomic_con(ruta, contenido, false)
}

/// [`write_atomic`] for a secret file: on Unix the temporary file is
/// created with mode `0600` from the first byte, so the renamed file is
/// never briefly world-readable; on Windows it simply inherits the
/// profile permissions, like [`write_atomic`].
pub fn write_atomic_privado(ruta: &Path, contenido: impl AsRef<[u8]>) -> io::Result<()> {
    write_atomic_con(ruta, contenido, true)
}

fn write_atomic_con(ruta: &Path, contenido: impl AsRef<[u8]>, privado: bool) -> io::Result<()> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if let Some(padre) = ruta.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(padre)?;
    }
    let contenido = contenido.as_ref();
    for _ in 0..100 {
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut nombre = ruta.file_name().unwrap_or_default().to_os_string();
        nombre.push(format!(".{}.{seq}.tmp", std::process::id()));
        let tmp = ruta.with_file_name(nombre);
        let creado = crear_temporal(&tmp, privado);
        let mut archivo = match creado {
            Ok(a) => a,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let hecho = {
            use std::io::Write;
            archivo.write_all(contenido).and_then(|()| archivo.flush())
        };
        // Closed before the rename: Windows may refuse to move an open file.
        drop(archivo);
        let hecho = hecho.and_then(|()| std::fs::rename(&tmp, ruta));
        if hecho.is_err() {
            let _ = std::fs::remove_file(&tmp);
            return hecho;
        }
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no unique temporary file name for atomic write",
    ))
}

fn crear_temporal(ruta: &Path, privado: bool) -> io::Result<File> {
    let mut opciones = std::fs::OpenOptions::new();
    opciones.write(true).create_new(true);
    #[cfg(unix)]
    if privado {
        use std::os::unix::fs::OpenOptionsExt;
        opciones.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = privado;
    opciones.open(ruta)
}

/// Cargo profile the installed skill builds with (`[profile.skill]`):
/// `target/skill` is what a trim must keep.
pub const SKILL_PROFILE: &str = "skill";

/// Free GB on the volume of `ruta`; infinite when it cannot be read
/// (fail-open: an unreadable disk never blocks or alarms). Reads through
/// [`crate::proceso::filesystem_free_bytes`], the single `statvfs` owner.
#[must_use]
pub fn free_gb(ruta: &Path) -> f64 {
    crate::proceso::filesystem_free_bytes(ruta)
        .map_or(f64::INFINITY, |bytes| bytes as f64 / 1_000_000_000.0)
}

/// The installed skill (`AGENT_RELAY_SKILL` or
/// `~/.agents/skills/agent-relay`): the single owner of this path,
/// so the launcher, the gate and the disk relief name the same dir.
#[must_use]
pub fn skill_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("AGENT_RELAY_SKILL") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    crate::entorno::casa()
        .unwrap_or_default()
        .join(".agents/skills/agent-relay")
}

/// Installed program of `skill` for a platform name (`os` as in
/// `std::env::consts::OS`): `bin/relay.exe` on Windows, `bin/relay`
/// elsewhere. The single path every caller that checks for or runs
/// the installed program uses, so the `.exe` suffix lives in one
/// place. Pure over (`skill`, `os`) so both platforms are testable
/// on any host.
#[must_use]
pub fn ruta_programa_instalado_para(skill: &Path, os: &str) -> PathBuf {
    let nombre = if os == "windows" {
        "relay.exe"
    } else {
        "relay"
    };
    skill.join("bin").join(nombre)
}

/// Installed program of `skill` on this platform:
/// [`ruta_programa_instalado_para`] with this process's `os`.
#[must_use]
pub fn ruta_programa_instalado(skill: &Path) -> PathBuf {
    ruta_programa_instalado_para(skill, std::env::consts::OS)
}

/// Name of the legacy directory, beside each repository, that held its
/// managed worktrees: the single owner of the legacy folder name.
/// New worktrees are born under [`WORKTREES_HOME`]; this name
/// only remains so the legacy roots can still be read while they drain.
pub const WORKTREES: &str = ".scrum-worktrees";

/// Name of the directory under the machine registry dir
/// ([`crate::entorno::agent_relay_dir`]) that holds every repository's
/// [`worktrees_root`]: new managed worktrees are born here.
pub const WORKTREES_HOME: &str = "worktrees";

/// `<parent>/<legacy folder>`: the legacy directory beside every
/// repository (or under the user's home, for the machine-wide roots)
/// that held each repository's worktrees before they moved under the
/// machine registry dir. Reading only; nothing new is born here.
#[must_use]
pub fn worktrees_dir(parent: &Path) -> PathBuf {
    parent.join(WORKTREES)
}

/// `<parent>/<legacy folder>/<repo>`: where the managed worktrees of
/// `project` lived before [`worktrees_root`] moved under the machine
/// registry dir. The legacy root drains on its own: a worktree there
/// retires with its request and is never recreated here.
#[must_use]
pub fn legacy_worktrees_root(project: &Path) -> PathBuf {
    let nombre = project.file_name().unwrap_or_default();
    worktrees_dir(project.parent().unwrap_or(project)).join(nombre)
}

/// `<casa>/worktrees/<repo>`, with the casa that already resolves
/// `AGENT_RELAY_DIR` ([`crate::entorno::agent_relay_dir`]): where the
/// managed worktrees of `project` (dev requests, lines, warm gate
/// slots) are born now. Two repositories with the same name in
/// different folders share this root, so whoever walks it must only
/// touch worktrees whose marker or receipt names `project`. Without a
/// resolvable casa the legacy root is the fallback.
#[must_use]
pub fn worktrees_root(project: &Path) -> PathBuf {
    let nombre = project.file_name().unwrap_or_default();
    crate::entorno::agent_relay_dir().map_or_else(
        || legacy_worktrees_root(project),
        |casa| casa.join(WORKTREES_HOME).join(nombre),
    )
}

/// Every root that can hold managed worktrees of `project`, newest
/// first: [`worktrees_root`], then [`legacy_worktrees_root`]. The
/// single list every walker of the roots reads, so no caller spells
/// the legacy dir; walkers skip roots they cannot read, so the legacy
/// entry costs nothing once it has drained.
#[must_use]
pub fn worktrees_roots(project: &Path) -> Vec<PathBuf> {
    let nueva = worktrees_root(project);
    let antigua = legacy_worktrees_root(project);
    if nueva == antigua {
        vec![nueva]
    } else {
        vec![nueva, antigua]
    }
}

/// The folder of one request's managed worktree: the legacy folder
/// when it exists on disk (the request was born there and keeps
/// delivering, relocating and closing there), otherwise the new one
/// under [`worktrees_root`]. The single answer every place that used
/// to spell `worktrees_root(project).join(id)` now shares.
#[must_use]
pub fn worktree_dir(project: &Path, id: &str) -> PathBuf {
    let antigua = legacy_worktrees_root(project).join(id);
    if antigua.exists() {
        antigua
    } else {
        worktrees_root(project).join(id)
    }
}

/// The machine-wide parents whose direct children are the per-repo
/// worktrees roots: the new `<casa>/worktrees` first, then the legacy
/// folder under home. The single list the disk notice sizes,
/// so both generations count while the legacy one drains.
#[must_use]
pub fn worktrees_parents(home: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if let Some(casa) = crate::entorno::agent_relay_dir() {
        out.push(casa.join(WORKTREES_HOME));
    }
    let antigua = worktrees_dir(home);
    if !out.contains(&antigua) {
        out.push(antigua);
    }
    out
}

/// Bytes under `dir`, without following symlinks.
fn target_bytes(dir: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(top) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&top) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            } else if meta.is_dir() {
                stack.push(entry.path());
            } else {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

/// Trims a cargo `target/` dir to what profile `keep` needs
/// (MAQUINA-DESPIERTA-DISCO): every sibling profile dir goes whole, the
/// `keep` dir and the top-level marker files stay. Only direct children of
/// `target` are judged, never symlinks, never anything outside. Returns
/// freed bytes, best-effort.
#[must_use]
pub fn trim_target_profile(target: &Path, keep: &str) -> u64 {
    let Ok(entries) = std::fs::read_dir(target) else {
        return 0;
    };
    let mut freed = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        if path.file_name().and_then(|n| n.to_str()) == Some(keep) {
            continue;
        }
        // Never leave the target: the child must resolve inside it, so a
        // swapped symlink cannot smuggle a target in.
        let canon_target = canonical(target).unwrap_or_else(|_| target.to_path_buf());
        let canon = canonical(&path).unwrap_or_else(|_| path.clone());
        if canon.parent() != Some(canon_target.as_path()) {
            continue;
        }
        freed = freed.saturating_add({
            let before = target_bytes(&canon);
            let _ = std::fs::remove_dir_all(&canon);
            let after = if canon.exists() {
                target_bytes(&canon)
            } else {
                0
            };
            before.saturating_sub(after)
        });
    }
    freed
}

/// Trims a cargo profile's `incremental/` to the newest dir of each
/// crate (INSTALAR-SIN-RESTOS): cargo gives every crate a fresh
/// `<crate>-<hash>` dir per dependency/compiler/option change and never
/// removes the old ones, so they grow without bound. The crate is the
/// name up to its last `-`; the newest by modification time stays. Only
/// direct children of `incremental/` are judged, never symlinks, never
/// anything outside; a name without `-` or a non-directory is left
/// alone. Returns freed bytes, best-effort: a missing `incremental/`
/// or a failed removal frees what it can and never errors.
#[must_use]
pub fn trim_incremental_restos(profile: &Path) -> u64 {
    let incremental = profile.join("incremental");
    let Ok(entries) = std::fs::read_dir(&incremental) else {
        return 0;
    };
    // (crate, name, modified, path) of every candidate dir.
    let mut candidates: Vec<(String, String, std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some((crate_name, _hash)) = name.rsplit_once('-') else {
            continue;
        };
        if crate_name.is_empty() {
            continue;
        }
        let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        candidates.push((crate_name.to_string(), name.to_string(), modified, path));
    }
    // Newest (mtime, then name for a deterministic tie-break) per crate.
    let mut keep: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    let mut newest: std::collections::BTreeMap<String, (std::time::SystemTime, String, PathBuf)> =
        std::collections::BTreeMap::new();
    for (crate_name, name, modified, path) in &candidates {
        let slot = newest
            .entry(crate_name.clone())
            .or_insert_with(|| (*modified, name.clone(), path.clone()));
        if (*modified, name) > (slot.0, &slot.1) {
            *slot = (*modified, name.clone(), path.clone());
        }
    }
    keep.extend(newest.values().map(|v| v.2.clone()));
    let canon_incremental = canonical(&incremental).unwrap_or_else(|_| incremental.to_path_buf());
    let mut freed = 0u64;
    for (_crate_name, _name, _modified, path) in &candidates {
        if keep.contains(path) {
            continue;
        }
        // Never leave incremental/: the child must resolve inside it, so
        // a swapped symlink cannot smuggle a target in.
        let canon = canonical(path).unwrap_or_else(|_| path.clone());
        if canon.parent() != Some(canon_incremental.as_path()) {
            continue;
        }
        freed = freed.saturating_add({
            let before = target_bytes(&canon);
            let _ = std::fs::remove_dir_all(&canon);
            let after = if canon.exists() {
                target_bytes(&canon)
            } else {
                0
            };
            before.saturating_sub(after)
        });
    }
    freed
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

/// Windows priority class of a spawned dev child: one step below normal,
/// so dev trees yield to gates and interactive work like niceness 10 does
/// on Unix (DEV-RECURSOS-ACOTADOS).
#[cfg(windows)]
pub const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

/// Windows own-group flag for a spawned dev child: the
/// `CREATE_NEW_PROCESS_GROUP` twin of Unix `process_group(0)`, so a group
/// kill of the launcher never reaches the dev.
#[cfg(windows)]
pub const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

/// Bakes low priority and the own process group into a spawn on Windows
/// (DEV-RECURSOS-ACOTADOS): raw `os::windows` surface lives in this module
/// (WIN-ARCHIVOS), so the dev-limits platform layer calls here instead of
/// naming the OS itself.
#[cfg(windows)]
pub fn apply_dev_spawn_flags(cmd: &mut std::process::Command) {
    use std::os::windows::process::CommandExt as _;
    cmd.creation_flags(BELOW_NORMAL_PRIORITY_CLASS | CREATE_NEW_PROCESS_GROUP);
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

/// File names a bare `name` can resolve to on Windows for a given
/// `PATHEXT` value (pure, so any platform can test it): a `name`
/// already carrying one of those extensions is searched as-is, and a
/// `name` without one is searched only with each extension, in
/// `PATHEXT` order — the bare name never counts there, because a
/// sibling extensionless script (the sh shim npm drops next to the
/// `.cmd` one) is not runnable by Windows and must not shadow it.
#[cfg(any(windows, test))]
fn program_candidates_with_pathext(name: &str, pathext: &str) -> Vec<String> {
    let exts: Vec<&str> = pathext.split(';').filter(|ext| !ext.is_empty()).collect();
    let name_lower = name.to_ascii_lowercase();
    if exts
        .iter()
        .any(|ext| name_lower.ends_with(&ext.to_ascii_lowercase()))
    {
        return vec![name.to_string()];
    }
    exts.iter()
        .map(|ext| format!("{name}{}", ext.to_ascii_lowercase()))
        .collect()
}

/// File names a bare `name` can resolve to: the name itself, except on
/// Windows where [`program_candidates_with_pathext`] applies (`sh` is
/// `sh.exe` there, and a `mcview.cmd` shim is a program too).
fn program_candidates(name: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        let pathext =
            std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string());
        program_candidates_with_pathext(name, &pathext)
    }
    #[cfg(not(windows))]
    {
        vec![name.to_string()]
    }
}

/// The executable `name` resolves to among `dirs`, searched directory
/// by directory (the first directory holding any candidate wins, like
/// a shell). A `name` with a path separator is only itself, never a
/// PATH hit. `None` when nothing resolves.
#[must_use]
pub fn resolve_program_in_dirs(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    if Path::new(name).components().count() > 1 {
        let ruta = PathBuf::from(name);
        return is_executable(&ruta).then_some(ruta);
    }
    let nombres = program_candidates(name);
    dirs.iter()
        .flat_map(|dir| nombres.iter().map(move |nombre| dir.join(nombre)))
        .find(|candidato| is_executable(candidato))
}

/// [`resolve_program_in_dirs`] over the directories of a `PATH` value.
#[must_use]
pub fn resolve_program_in(name: &str, path: &std::ffi::OsStr) -> Option<PathBuf> {
    let dirs: Vec<PathBuf> = std::env::split_paths(path).collect();
    resolve_program_in_dirs(name, &dirs)
}

/// The executable `name` resolves to on this process's `PATH` (see
/// [`resolve_program_in_dirs`]). Spawning the resolved path is what
/// finds a `.cmd` double or shim on Windows: `Command::new(name)`
/// alone only ever finds the `.exe` spellings.
#[must_use]
pub fn resolve_program(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    resolve_program_in(name, &path)
}

/// True when `programa` is an executable on PATH. Windows resolves it
/// like a shell does, trying each `PATHEXT` extension (`sh` is
/// `sh.exe` there), so a probe agrees with a spawn; Unix uses the bare
/// name and the executable bit.
#[must_use]
pub fn programa_en_path(programa: &str) -> bool {
    resolve_program(programa).is_some()
}

/// Portable home directory, owned by [`crate::entorno::casa`]:
/// `HOME`, then `USERPROFILE`, then `HOMEDRIVE`/`HOMEPATH` (the Windows
/// spellings of the same place). Thin alias so scan callers keep their
/// `fs::` path without reading the environment directly (the
/// `primitivas_unicas` lock only allows raw `HOME` reads in `entorno`).
/// No `cfg`: every platform resolves the same way.
#[must_use]
pub fn home_dir() -> Option<PathBuf> {
    crate::entorno::casa()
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

/// Outcome of [`clone_dir_cow`]: copied, or left alone with the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CowClone {
    /// `dst` now holds an independent copy of `src`: a copy-on-write clone
    /// where the platform has one, a plain copy where it does not (Windows).
    Cloned,
    /// No copy at all on this machine or filesystem: the caller proceeds
    /// without a seed (fail-open). Carries the one-line reason.
    Unsupported(String),
}

/// Copies `src` (file or directory) to `dst`: a copy-on-write clone where
/// the platform has one, so the copy shares blocks with the source and the
/// seed never sees a dev write; a plain recursive copy on Windows, which
/// is still independent (no shared blocks, but no shared files either).
/// Modification times survive (cargo compares mtimes) and symlinks stay
/// symlinks.
///
/// Fail-open by design: without any copy the result is
/// [`CowClone::Unsupported`], never an error. `dst` must not exist; a
/// partial `dst` after an error is removed best-effort.
///
/// One primitive, split by `cfg` (never an adapter):
/// - macOS: `cp -cR -p`, after a `cp -c` probe proves the destination
///   filesystem clones (free space barely moves); otherwise Unsupported.
/// - Linux: `cp --reflink=auto -a`: a clone where the filesystem has
///   reflinks, a plain copy where it does not (ext4), like Windows.
/// - Windows: plain recursive copy (no clone primitive): file mtimes and
///   links survive, block sharing does not.
/// - elsewhere: Unsupported.
pub fn clone_dir_cow(src: &Path, dst: &Path) -> io::Result<CowClone> {
    if std::fs::symlink_metadata(src).is_err() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("clone source missing: {}", src.display()),
        ));
    }
    if std::fs::symlink_metadata(dst).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("clone destination exists: {}", dst.display()),
        ));
    }
    #[cfg(target_os = "macos")]
    {
        macos_clone(src, dst)
    }
    #[cfg(target_os = "linux")]
    {
        linux_clone(src, dst)
    }
    #[cfg(windows)]
    {
        windows_copy(src, dst)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = (src, dst);
        return Ok(CowClone::Unsupported(
            "no copy primitive on this platform".to_string(),
        ));
    }
}

/// Removes `path` best-effort, whether file, symlink or directory.
fn remove_maybe(path: &Path) {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink()) {
        let _ = std::fs::remove_dir_all(path);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

/// macOS half of [`clone_dir_cow`]: probe, then `cp -cR -p`.
#[cfg(target_os = "macos")]
fn macos_clone(src: &Path, dst: &Path) -> io::Result<CowClone> {
    if !cow_available(dst)? {
        return Ok(CowClone::Unsupported(
            "destination filesystem does not clone (no copy-on-write)".to_string(),
        ));
    }
    let status = std::process::Command::new("cp")
        .arg("-cR")
        .arg("-p")
        .arg(src)
        .arg(dst)
        .status()?;
    if !status.success() {
        remove_maybe(dst);
        return Err(io::Error::other(format!("cp -cR -p failed: {status}")));
    }
    Ok(CowClone::Cloned)
}

/// True when the filesystem holding `dst` clones: `clonefile(2)` of a
/// one-byte probe beside `dst` succeeds. The kernel answers the capability
/// itself (`ENOTSUP`/`EXDEV` without it), so concurrent writers cannot
/// skew it. The old probe compared `df` free space around an 8 MiB clone
/// and read as unavailable on a busy machine (2026-12-16: a merge gate
/// red in `seed_target::pruning_still_frees_the_cloned_build_dir` while
/// six sibling clones on the same volume succeeded). Any failure reads as
/// unavailable (fail-open, the safe direction); the probe files are
/// removed either way.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn cow_available(dst: &Path) -> io::Result<bool> {
    use std::ffi::CString;
    let dir = dst.parent().unwrap_or(dst);
    let tag = format!(".relay-cow-probe-{}", std::process::id());
    let probe = dir.join(&tag);
    let probe_copy = dir.join(format!("{tag}-copy"));
    let _ = std::fs::remove_file(&probe_copy);
    std::fs::write(&probe, [0u8])?;
    let rutas = (
        CString::new(probe.as_os_str().as_encoded_bytes()),
        CString::new(probe_copy.as_os_str().as_encoded_bytes()),
    );
    let clona = match rutas {
        // SAFETY: both pointers are live NUL-terminated paths for the
        // duration of the call; `clonefile` only reads them.
        (Ok(origen), Ok(destino)) => unsafe {
            libc::clonefile(origen.as_ptr(), destino.as_ptr(), 0) == 0
        },
        _ => false,
    };
    let _ = std::fs::remove_file(&probe);
    let _ = std::fs::remove_file(&probe_copy);
    Ok(clona)
}

/// Linux half of [`clone_dir_cow`]: `--reflink=auto` shares blocks where the
/// filesystem can and copies them where it cannot. ext4 has no reflinks: with
/// `always`, no tree on it ever got its dependencies or its seed.
#[cfg(target_os = "linux")]
fn linux_clone(src: &Path, dst: &Path) -> io::Result<CowClone> {
    let out = std::process::Command::new("cp")
        .arg("--reflink=auto")
        .arg("-a")
        .arg(src)
        .arg(dst)
        .output()?;
    if out.status.success() {
        return Ok(CowClone::Cloned);
    }
    remove_maybe(dst);
    Ok(CowClone::Unsupported(format!(
        "cp --reflink=auto failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    )))
}

/// Windows half of [`clone_dir_cow`]: Windows has no copy-on-write clone
/// primitive, so the same primitive falls back to a plain recursive copy
/// instead of failing. The seed stays independent (a dev write never
/// reaches it); only block sharing is lost.
#[cfg(windows)]
fn windows_copy(src: &Path, dst: &Path) -> io::Result<CowClone> {
    if let Err(e) = copy_tree(src, dst) {
        remove_maybe(dst);
        return Err(e);
    }
    Ok(CowClone::Cloned)
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn write_atomic_creates_the_parent_replaces_and_leaves_no_temp() {
        let dir = tempfile::tempdir().unwrap();
        let ruta = dir.path().join("a/b/state.json");
        write_atomic(&ruta, "one").unwrap();
        write_atomic(&ruta, b"two").unwrap();
        assert_eq!(std::fs::read_to_string(&ruta).unwrap(), "two");
        let hermanos: Vec<_> = std::fs::read_dir(ruta.parent().unwrap()).unwrap().collect();
        assert_eq!(hermanos.len(), 1, "no temp file left behind");
        let sobre_dir = dir.path().join("a");
        assert!(
            write_atomic(&sobre_dir, "x").is_err(),
            "a directory is not replaced"
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn write_atomic_privado_nace_con_modo_0600_en_unix() {
        let dir = tempfile::tempdir().unwrap();
        let ruta = dir.path().join("secreto.toml");
        write_atomic_privado(&ruta, "token-sintetico").unwrap();
        assert_eq!(std::fs::read_to_string(&ruta).unwrap(), "token-sintetico");
        // A rewrite keeps the private mode: the temp file is born 0600
        // and renamed over the previous one.
        write_atomic_privado(&ruta, "otro").unwrap();
        assert_eq!(std::fs::read_to_string(&ruta).unwrap(), "otro");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let modo = std::fs::metadata(&ruta).unwrap().permissions().mode() & 0o777;
            assert_eq!(modo, 0o600, "the secret file is born with mode 0600");
        }
        let hermanos: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(hermanos.len(), 1, "no temp file left behind");
    }

    #[test]
    fn resolve_program_picks_the_first_directory_holding_the_tool() {
        let primero = tempfile::tempdir().unwrap();
        let segundo = tempfile::tempdir().unwrap();
        let ruta_primero = crate::testkit::bin::write_double(
            primero.path(),
            "herramienta-sintetica",
            "#!/bin/sh\n",
            "@echo off\r\n",
        );
        let _ruta_segundo = crate::testkit::bin::write_double(
            segundo.path(),
            "herramienta-sintetica",
            "#!/bin/sh\n",
            "@echo off\r\n",
        );
        let dirs = vec![primero.path().to_path_buf(), segundo.path().to_path_buf()];
        assert_eq!(
            resolve_program_in_dirs("herramienta-sintetica", &dirs),
            Some(ruta_primero),
            "the first PATH directory wins, whatever a later one holds"
        );
        assert_eq!(resolve_program_in_dirs("ausente-sintetica", &dirs), None);
    }

    #[test]
    fn bare_name_candidates_carry_only_pathext_extensions_in_order() {
        let nombres = program_candidates_with_pathext("util-sintetica", ".COM;.EXE;.BAT;.CMD");
        assert_eq!(
            nombres,
            [
                "util-sintetica.com",
                "util-sintetica.exe",
                "util-sintetica.bat",
                "util-sintetica.cmd"
            ],
            "the bare name never counts on Windows: only the PATHEXT spellings, in order"
        );
        assert!(!nombres.iter().any(|n| n == "util-sintetica"));
    }

    #[test]
    fn name_already_carrying_a_pathext_extension_is_searched_as_is() {
        for nombre in [
            "util-sintetica.exe",
            "util-sintetica.EXE",
            "util-sintetica.cmd",
        ] {
            assert_eq!(
                program_candidates_with_pathext(nombre, ".COM;.EXE;.BAT;.CMD"),
                [nombre],
                "{nombre} already carries a PATHEXT extension"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_resolves_the_cmd_sibling_over_the_bare_script() {
        let dir = tempfile::tempdir().unwrap();
        let bare = dir.path().join("util-sintetica");
        std::fs::write(&bare, "#!/bin/sh\n").unwrap();
        make_executable(&bare).unwrap();
        let cmd = crate::testkit::bin::write_double(
            dir.path(),
            "util-sintetica",
            "#!/bin/sh\n",
            "@echo off\r\n",
        );
        assert_eq!(
            resolve_program_in_dirs("util-sintetica", &[dir.path().to_path_buf()]),
            Some(cmd),
            "the extensionless sh script does not shadow the runnable .cmd sibling"
        );
    }

    #[test]
    fn worktrees_root_lives_under_worktrees_dir() {
        let parent = Path::new("/x");
        let dir = worktrees_dir(parent);
        assert_eq!(dir.parent(), Some(parent));
        assert_eq!(dir.file_name(), Some(std::ffi::OsStr::new(WORKTREES)));
        let home = Path::new("/home/u");
        assert_eq!(worktrees_dir(home).parent(), Some(home));
    }

    #[test]
    fn worktrees_root_is_under_the_machine_registry_dir() {
        let guard = crate::testkit::IsolatedHome::new().with_registry_dir();
        let casa = guard.path().unwrap().join(".agent-relay");
        let project = Path::new("/x/app");
        assert_eq!(
            worktrees_root(project),
            casa.join("worktrees").join("app"),
            "new worktrees are born under the registry dir"
        );
    }

    fn mtime_of(path: &Path) -> std::time::SystemTime {
        std::fs::metadata(path).unwrap().modified().unwrap()
    }

    fn seed_fixture(root: &Path) -> PathBuf {
        let src = root.join("seed");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("a.txt"), "seed content").unwrap();
        std::fs::write(src.join("sub").join("big.txt"), "nested").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("a.txt", src.join("link.txt")).unwrap();
        // Old mtimes: the clone must carry them over (cargo compares mtimes).
        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_577_836_860);
        for path in [
            src.join("a.txt"),
            src.join("sub").join("big.txt"),
            src.join("sub"),
            src.clone(),
        ] {
            let set = fijar_mtime(&path, old);
            assert!(set.is_ok(), "old mtime of {}: {set:?}", path.display());
        }
        src
    }

    #[test]
    fn missing_source_is_an_error() {
        let d = std::env::temp_dir().join(format!("relay-cow-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let err = clone_dir_cow(&d.join("nope"), &d.join("dst")).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn existing_destination_is_an_error() {
        let d = std::env::temp_dir().join(format!("relay-cow-exists-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("dst")).unwrap();
        std::fs::write(d.join("src.txt"), "x").unwrap();
        let err = clone_dir_cow(&d.join("src.txt"), &d.join("dst")).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The capability answer ignores concurrent writers: a writer filling
    /// the same volume beside the probe never turns it into «unavailable»
    /// (the old free-space probe did, 2026-12-16).
    #[cfg(target_os = "macos")]
    #[test]
    fn cow_probe_holds_under_a_concurrent_writer() {
        let d = std::env::temp_dir().join(format!("relay-cow-busy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let alto = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let escritor = {
            let (d, alto) = (d.clone(), std::sync::Arc::clone(&alto));
            std::thread::spawn(move || {
                let bloque = vec![7u8; 16 << 20];
                while !alto.load(std::sync::atomic::Ordering::Relaxed) {
                    let _ = std::fs::write(d.join("ruido"), &bloque);
                    let _ = std::fs::remove_file(d.join("ruido"));
                }
            })
        };
        let respuestas: Vec<bool> = (0..8)
            .map(|_| cow_available(&d.join("dst")).unwrap())
            .collect();
        alto.store(true, std::sync::atomic::Ordering::Relaxed);
        escritor.join().unwrap();
        let _ = std::fs::remove_dir_all(&d);
        assert!(respuestas.iter().all(|r| *r), "{respuestas:?}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_clone_shares_blocks_and_keeps_mtimes() {
        let d = std::env::temp_dir().join(format!("relay-cow-mac-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let src = seed_fixture(&d);
        let dst = d.join("clone");
        // `Cloned` already proves the probe measured shared blocks; a
        // second free-space check here would race concurrent writers on a
        // busy machine.
        assert_eq!(clone_dir_cow(&src, &dst).unwrap(), CowClone::Cloned);
        assert_eq!(
            std::fs::read_to_string(dst.join("a.txt")).unwrap(),
            "seed content"
        );
        assert_eq!(mtime_of(&dst.join("a.txt")), mtime_of(&src.join("a.txt")));
        assert_eq!(
            mtime_of(&dst.join("sub").join("big.txt")),
            mtime_of(&src.join("sub").join("big.txt"))
        );
        assert_eq!(
            std::fs::read_link(dst.join("link.txt"))
                .unwrap()
                .as_os_str(),
            "a.txt"
        );
        // A dev write lands on the copy: the seed never sees it.
        std::fs::write(dst.join("a.txt"), "dev change").unwrap();
        assert_eq!(
            std::fs::read_to_string(src.join("a.txt")).unwrap(),
            "seed content"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_clone_copies_on_any_filesystem_and_stays_independent() {
        let d = std::env::temp_dir().join(format!("relay-cow-linux-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let src = seed_fixture(&d);
        let dst = d.join("clone");
        assert_eq!(clone_dir_cow(&src, &dst).unwrap(), CowClone::Cloned);
        assert_eq!(
            std::fs::read_to_string(dst.join("a.txt")).unwrap(),
            "seed content"
        );
        assert_eq!(mtime_of(&dst.join("a.txt")), mtime_of(&src.join("a.txt")));
        std::fs::write(dst.join("a.txt"), "dev change").unwrap();
        assert_eq!(
            std::fs::read_to_string(src.join("a.txt")).unwrap(),
            "seed content"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    #[test]
    fn other_platforms_report_unsupported() {
        let d = std::env::temp_dir().join(format!("relay-cow-other-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("src.txt"), "x").unwrap();
        let outcome = clone_dir_cow(&d.join("src.txt"), &d.join("dst")).unwrap();
        assert!(matches!(outcome, CowClone::Unsupported(_)));
        assert!(!d.join("dst").exists(), "unsupported leaves no seed behind");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Windows has no copy-on-write primitive: the same primitive falls back
    /// to a plain copy, still independent from the seed, with file mtimes.
    #[cfg(windows)]
    #[test]
    fn windows_copy_is_independent_and_keeps_mtimes() {
        let d = std::env::temp_dir().join(format!("relay-cow-win-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let src = seed_fixture(&d);
        let dst = d.join("copy");
        assert_eq!(clone_dir_cow(&src, &dst).unwrap(), CowClone::Cloned);
        assert_eq!(
            std::fs::read_to_string(dst.join("a.txt")).unwrap(),
            "seed content"
        );
        assert_eq!(mtime_of(&dst.join("a.txt")), mtime_of(&src.join("a.txt")));
        assert_eq!(
            mtime_of(&dst.join("sub").join("big.txt")),
            mtime_of(&src.join("sub").join("big.txt"))
        );
        std::fs::write(dst.join("a.txt"), "dev change").unwrap();
        assert_eq!(
            std::fs::read_to_string(src.join("a.txt")).unwrap(),
            "seed content"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn trim_keeps_the_profile_and_skips_symlinks() {
        let base = tempfile::tempdir().unwrap();
        let target = base.path().join("target");
        for perfil in ["skill", "debug"] {
            let dir = target.join(perfil);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("blob.rlib"), vec![9u8; 512]).unwrap();
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/tmp", target.join("enlace")).unwrap();
        }
        let freed = trim_target_profile(&target, SKILL_PROFILE);
        assert!(freed > 0, "the foreign profile frees bytes");
        assert!(target.join("skill").is_dir(), "the skill profile stays");
        assert!(!target.join("debug").exists(), "foreign profiles go");
        #[cfg(unix)]
        {
            assert!(target.join("enlace").is_symlink(), "links are never judged");
        }
    }

    #[test]
    fn trim_incremental_keeps_the_newest_of_each_crate() {
        let base = tempfile::tempdir().unwrap();
        let profile = base.path().join("perfil");
        let incremental = profile.join("incremental");
        let viejo_mtime = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let nuevo_mtime = viejo_mtime + std::time::Duration::from_secs(3600);
        let mk = |name: &str, bytes: usize, mtime: std::time::SystemTime| {
            let dir = incremental.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("blob"), vec![7u8; bytes]).unwrap();
            fijar_mtime(&dir, mtime).unwrap();
            dir
        };
        let viejo = mk("crateuno-hashviejo", 512, viejo_mtime);
        let nuevo = mk("crateuno-hashnuevo", 256, nuevo_mtime);
        let solo = mk("otrocrate-hashsolo", 128, viejo_mtime);
        let sin_guion = mk("sin-guion-esto-no", 64, viejo_mtime);
        // Name without '-' and a loose file are never judged.
        let sin_dash = incremental.join("sindash");
        std::fs::create_dir_all(&sin_dash).unwrap();
        let suelto = incremental.join("archivo-suelto");
        std::fs::write(&suelto, b"suelto").unwrap();
        #[cfg(unix)]
        let fuera = {
            let dir = base.path().join("fuera");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("blob"), b"fuera").unwrap();
            std::os::unix::fs::symlink(&dir, incremental.join("enlacecrate-hashnuevo")).unwrap();
            dir
        };
        let freed = trim_incremental_restos(&profile);
        assert_eq!(freed, 512, "only the stale crate dir frees its bytes");
        assert!(!viejo.exists(), "the older dir of the crate goes");
        assert!(nuevo.is_dir(), "the newest dir of the crate stays");
        assert!(solo.is_dir(), "a crate with a single dir stays");
        assert!(sin_guion.is_dir(), "only the newest of that crate too");
        assert!(sin_dash.is_dir(), "a name without '-' is never touched");
        assert!(suelto.is_file(), "a loose file is never touched");
        #[cfg(unix)]
        {
            assert!(
                incremental.join("enlacecrate-hashnuevo").is_symlink(),
                "links are never judged"
            );
            assert!(
                fuera.join("blob").is_file(),
                "nothing outside incremental/ is touched"
            );
        }
        // Tied mtimes: exactly one of the crate stays.
        let empate_a = mk("empate-hashaaa", 64, viejo_mtime);
        let empate_b = mk("empate-hashbbb", 64, viejo_mtime);
        let _ = trim_incremental_restos(&profile);
        assert!(
            empate_a.is_dir() ^ empate_b.is_dir(),
            "on a tie exactly one dir of the crate stays"
        );
        // Missing incremental/: 0 and no error.
        let vacio = base.path().join("vacio");
        std::fs::create_dir_all(&vacio).unwrap();
        assert_eq!(trim_incremental_restos(&vacio), 0);
    }
}

#[cfg(test)]
mod lock_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    /// The lock file opens read+write, so a lock can be taken and it
    /// excludes a second holder until the first drops (on Windows an
    /// append-only handle cannot be locked at all).
    #[test]
    fn lock_path_excludes_a_second_holder_until_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let ruta = dir.path().join("x.lock");
        let primero = lock_path(&ruta).unwrap();
        let segundo = try_lock_path(&ruta);
        assert_eq!(
            segundo.unwrap_err().kind(),
            io::ErrorKind::WouldBlock,
            "a held lock is busy"
        );
        drop(primero);
        // A test spawning `cp`/`touch` in parallel forks a child that holds
        // a copy of the descriptor until its exec closes it (flock is per
        // open file description), so the release is waited, not raced.
        let hasta = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut libre = try_lock_path(&ruta).is_ok();
        while !libre && std::time::Instant::now() < hasta {
            std::thread::sleep(std::time::Duration::from_millis(20));
            libre = try_lock_path(&ruta).is_ok();
        }
        assert!(libre, "dropping releases it");
    }

    /// A directory lock works on every platform (Windows cannot open or
    /// lock a directory: it locks a file inside it).
    #[test]
    fn lock_dir_locks_a_real_directory() {
        let dir = tempfile::tempdir().unwrap();
        let candado = lock_dir(dir.path());
        assert!(candado.is_ok(), "directory lock: {candado:?}");
    }

    /// A directory's mtime is reachable on every platform (Windows needs
    /// a backup-semantics handle, not `File::open`).
    #[test]
    fn set_modified_reaches_a_directory() {
        let dir = tempfile::tempdir().unwrap();
        let cuando = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000);
        set_modified(dir.path(), cuando).unwrap();
        let leido = std::fs::metadata(dir.path()).unwrap().modified().unwrap();
        assert_eq!(leido, cuando);
    }

    /// `canonical` documents "without the Windows verbatim prefix", also
    /// for a path that arrives carrying one (a marker written through
    /// `std::fs::canonicalize`): spellings compare equal as PathBufs.
    #[cfg(windows)]
    #[test]
    fn canonical_drops_a_verbatim_prefix_the_caller_carries() {
        let dir = tempfile::tempdir().unwrap();
        let verbatim = std::fs::canonicalize(dir.path()).unwrap();
        assert!(verbatim.to_string_lossy().starts_with(r"\\?\"));
        let resolved = canonical(&verbatim).unwrap();
        assert_eq!(resolved, sin_verbatim(&verbatim));
        assert_eq!(canonical(dir.path()).unwrap(), resolved);
        assert!(misma_ruta(&verbatim, dir.path()));
        assert!(misma_ruta(
            Path::new(r"\\?\C:\no\existe\app"),
            Path::new(r"C:\no\existe\app"),
        ));
    }

    /// git answers with the long name of a directory whose route the
    /// caller spelled in 8.3 form (`RUNNER~1`): both are one path.
    #[cfg(windows)]
    #[test]
    fn a_short_name_and_its_long_name_are_the_same_path() {
        let dir = tempfile::tempdir().unwrap();
        let long = dir.path().join("a long directory name");
        std::fs::create_dir(&long).unwrap();
        let short = dir.path().join("ALONGD~1");
        if !short.is_dir() {
            return; // this volume does not create short names
        }
        assert!(misma_ruta(&short, &long));
        assert_eq!(canonical(&short).unwrap(), canonical(&long).unwrap());
        assert_eq!(absolute_as_typed(&short).unwrap(), short);
    }

    #[test]
    fn misma_ruta_compares_resolved_paths_not_spellings() {
        assert!(misma_ruta(Path::new("."), Path::new("./")));
        assert!(!misma_ruta(Path::new("/"), Path::new("/tmp")));
        assert!(!misma_ruta(
            Path::new("/no/existe/uno"),
            Path::new("/no/existe/dos")
        ));
    }

    /// A bare `C:\...` remote is exactly what git cannot read; the
    /// fixture remote built by `testkit` pushes through the fixed URL.
    #[test]
    fn con_remoto_pushes_over_the_local_url() {
        let dir = tempfile::tempdir().unwrap();
        let resultado = crate::testkit::git::with_remote(dir.path(), "app");
        assert!(resultado.is_ok(), "{resultado:?}");
    }
}
