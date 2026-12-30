//! Process-tree termination (DEV-MUERE-ENTERO): killing only the PID
//! leaves its children orphaned (a `cargo test` in the background, the test
//! binary and the `relay` it spawns lived 13 h 50 after their dev died).
//! `terminar_arbol` walks the ppid table, so a grandchild in another process
//! group is still found, SIGTERMs everybody, then SIGKILLs whoever is still
//! alive past the grace period. `descartar --detener`, the watcher's cut and
//! `lanzar::terminar` share this one function.
//!
//! Portable contract, one owner: on unix this file uses `nix` (signals)
//! and a `sysinfo` snapshot ([`listar`]); on Windows it uses Job Objects (a kill-on-close job holds every
//! detached child, so orphans die with the launcher) plus a ToolHelp ppid
//! walk for trees started elsewhere. No caller knows which OS it runs on.
//! Raw `unsafe` lives only behind `#[allow]` here (the Windows calls) and in
//! `fs.rs` (the unix `statvfs` read): no second process module may grow
//! elsewhere (see `primitivas_unicas`).

#![deny(unsafe_code)]
// The only `unsafe` in this module lives in the `windows` submodule below
// (raw OS calls have no safe wrapper, explicitly allowed there); unix has
// no `unsafe` at all, and no second process module may grow elsewhere
// (see `primitivas_unicas`). `fs.rs` holds the workspace's other scoped
// `unsafe` (the unix `statvfs` read).

use std::collections::HashMap;
use std::collections::HashSet;
use std::time::{Duration, Instant};

use serde_json::Value;

#[cfg(unix)]
use nix::sys::signal::{kill, Signal};
#[cfg(unix)]
use nix::unistd::Pid;

/// Grace between SIGTERM and SIGKILL: short, so a hung harness is reaped
/// fast but a cooperative tree still dies cleanly.
pub const GRACIA: Duration = Duration::from_millis(1000);
/// Poll step while waiting for the tree to die.
const PASO: Duration = Duration::from_millis(50);
/// Bound on the wait after SIGKILL: no caller hangs on an unreaped zombie.
const LIMITE_KILL: Duration = Duration::from_secs(2);

/// The Windows half of the contract: Job Objects, ToolHelp snapshots and
/// console breaks. Every function here is best-effort like its unix twin
/// (an unreadable table reads as an empty tree, a dead pid reads as dead).
/// The only `unsafe` in the workspace lives here (raw OS calls have no safe
/// wrapper); no second process module may grow elsewhere (see
/// `primitivas_unicas`).
#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, STILL_ACTIVE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, GetExitCodeProcess, GetProcessTimes, OpenProcess,
        TerminateProcess, CREATE_NEW_PROCESS_GROUP, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_TERMINATE,
    };

    /// Still running. A just-exited pid whose handle is gone reads as dead;
    /// an inaccessible pid (another user, a protected process) also reads
    /// as dead: the gate only watches its own children, never foreign ones.
    pub(super) fn viva(pid: i32) -> bool {
        let Ok(pid) = u32::try_from(pid) else {
            return false;
        };
        if pid == 0 {
            return false;
        }
        unsafe {
            let proceso = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if proceso.is_null() {
                return false;
            }
            let mut codigo = 0u32;
            let ok = GetExitCodeProcess(proceso, &mut codigo);
            CloseHandle(proceso);
            ok != 0 && codigo == STILL_ACTIVE as u32
        }
    }

    /// Parent pid of this process from a ToolHelp snapshot (the ppid walk the
    /// unix twin reads from the OS). Falls back to its own pid when the
    /// snapshot is unreadable, like the callers did before.
    pub(super) fn padre_propio() -> u32 {
        let propio = unsafe { GetCurrentProcessId() };
        let mut padre = propio;
        unsafe {
            let foto = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if foto == INVALID_HANDLE_VALUE {
                return propio;
            }
            let mut entrada: PROCESSENTRY32W = std::mem::zeroed();
            entrada.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut ok = Process32FirstW(foto, &mut entrada);
            while ok != 0 {
                if entrada.th32ProcessID == propio {
                    padre = entrada.th32ParentProcessID;
                    break;
                }
                ok = Process32NextW(foto, &mut entrada);
            }
            CloseHandle(foto);
        }
        padre
    }

    /// CPU time (user + system, ms) and peak working set (MB) of this
    /// process. Times come from `GetProcessTimes`, memory from
    /// `GetProcessMemoryInfo`; zeros when unreadable.
    pub(super) fn uso_propio() -> super::Uso {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        let ms = |t: FILETIME| {
            (u64::from(t.dwLowDateTime) | (u64::from(t.dwHighDateTime) << 32)) as f64 / 10_000.0
        };
        unsafe {
            let proceso = GetCurrentProcess();
            let mut creacion: FILETIME = std::mem::zeroed();
            let mut salida: FILETIME = std::mem::zeroed();
            let mut nucleo: FILETIME = std::mem::zeroed();
            let mut usuario: FILETIME = std::mem::zeroed();
            if GetProcessTimes(
                proceso,
                &mut creacion,
                &mut salida,
                &mut nucleo,
                &mut usuario,
            ) == 0
            {
                return super::Uso {
                    cpu_ms: 0.0,
                    rss_mb: None,
                };
            }
            let mut memoria: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            let rss = if GetProcessMemoryInfo(
                proceso,
                &mut memoria,
                std::mem::size_of_val(&memoria) as u32,
            ) != 0
            {
                Some(memoria.PeakWorkingSetSize as f64 / 1024.0 / 1024.0)
            } else {
                None
            };
            super::Uso {
                cpu_ms: ms(usuario) + ms(nucleo),
                rss_mb: rss,
            }
        }
    }
    /// Hard end of one process. Never fails, never blocks.
    pub(super) fn terminar(pid: i32) {
        let _ = terminar_seguro(pid);
    }

    /// Hard end of one process, reporting whether the kill was delivered.
    pub(super) fn terminar_seguro(pid: i32) -> bool {
        if pid <= 0 {
            return false;
        }
        let Ok(pid) = u32::try_from(pid) else {
            return false;
        };
        unsafe {
            let proceso = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if proceso.is_null() {
                return false;
            }
            let entregado = TerminateProcess(proceso, 1) != 0;
            CloseHandle(proceso);
            entregado
        }
    }

    /// Holds `hijo` in a kill-on-close job: anything still running when the
    /// reaper thread exits dies with it, so no orphan survives the launcher.
    /// `None` when the child cannot join a job (already jobbed): the caller
    /// still reaps it, it just loses the orphan net.
    pub(super) fn trabajo_para(hijo: &std::process::Child) -> Option<HANDLE> {
        use std::os::windows::io::AsRawHandle;
        unsafe {
            let trabajo = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if trabajo.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let fijado = SetInformationJobObject(
                trabajo,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const std::ffi::c_void,
                std::mem::size_of_val(&info) as u32,
            );
            let proceso = hijo.as_raw_handle() as HANDLE;
            if fijado == 0 || AssignProcessToJobObject(trabajo, proceso) == 0 {
                CloseHandle(trabajo);
                return None;
            }
            Some(trabajo)
        }
    }

    /// Releases the job after the child was reaped.
    pub(super) fn cerrar_trabajo(trabajo: HANDLE) {
        unsafe {
            CloseHandle(trabajo);
        }
    }

    pub(super) const GRUPO_NUEVO: u32 = CREATE_NEW_PROCESS_GROUP;
}

#[cfg(unix)]
fn senal(pid: i32, sig: Signal) {
    if pid > 0 {
        let _ = kill(Pid::from_raw(pid), sig);
    }
}

/// Soft end of one process: SIGTERM on unix; on Windows the hard end, as
/// Windows has no per-process soft signal. A console break
/// (`GenerateConsoleCtrlEvent`) to a pid that is not a group leader reaches
/// every process on the console: it broke the CI runner's own shell and
/// would hit the user's terminal. Never fails.
pub fn senal_suave(pid: i32) {
    #[cfg(unix)]
    senal(pid, Signal::SIGTERM);
    #[cfg(windows)]
    windows::terminar(pid);
}

/// Detaches `cmd` so the launcher's own group kill never reaches the child:
/// its own process group on unix, a new console group (plus a kill-on-close
/// job in [`soltar`]) on Windows. Every detached spawn goes through here.
pub fn detach(cmd: &mut std::process::Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(windows::GRUPO_NUEVO);
    }
}

/// Makes the spawned agent answer for itself to macOS privacy (TCC).
///
/// macOS charges a child's file access to the app that launched it: without
/// this, every privacy prompt an agent raises (claude, grok, opencode)
/// names relay, and an unsigned relay loses each grant on every update. The
/// child execs through `posix_spawn` in place (`POSIX_SPAWN_SETEXEC`, same
/// pid) with responsibility disclaimed, so the prompt names the agent CLI
/// the user already trusts. `env` is the child's whole environment (std
/// applies `Command::env` only at its own exec, after this hook). Call it
/// last: it replaces the exec. A no-op elsewhere, and fail-open: if the
/// disclaiming exec fails, the plain exec runs with `cmd`'s own setup.
pub fn responsable_propio(cmd: &mut std::process::Command, env: &[(String, String)]) {
    #[cfg(target_os = "macos")]
    macos::responsable_propio(cmd, env);
    #[cfg(not(target_os = "macos"))]
    let _ = (cmd, env);
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod macos {
    use std::ffi::{c_char, c_int, CString};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::process::CommandExt;

    extern "C" {
        // libsystem SPI (also used by terminals and Chromium): the spawned
        // process is its own responsible process for TCC.
        fn responsibility_spawnattrs_setdisclaim(
            attrs: *mut libc::posix_spawnattr_t,
            disclaim: c_int,
        ) -> c_int;
    }

    /// Everything the child needs, built before the fork: after it only
    /// `posix_spawnp` runs (no allocation in the forked child).
    struct Exec {
        programa: CString,
        _args: Vec<CString>,
        argv: Vec<*const c_char>,
        _vars: Vec<CString>,
        envp: Vec<*const c_char>,
        attr: libc::posix_spawnattr_t,
    }

    // SAFETY: `argv`/`envp` point into `_args`/`_vars`, owned by the same value
    // and never mutated after construction; `attr` is only read.
    unsafe impl Send for Exec {}
    unsafe impl Sync for Exec {}

    impl Drop for Exec {
        fn drop(&mut self) {
            // SAFETY: `attr` was initialized in `nuevo` and is destroyed once.
            unsafe {
                libc::posix_spawnattr_destroy(&raw mut self.attr);
            }
        }
    }

    impl Exec {
        fn nuevo(cmd: &std::process::Command, env: &[(String, String)]) -> Option<Self> {
            let programa = CString::new(cmd.get_program().as_bytes()).ok()?;
            let mut args = vec![programa.clone()];
            for a in cmd.get_args() {
                args.push(CString::new(a.as_bytes()).ok()?);
            }
            let mut argv: Vec<*const c_char> = args.iter().map(|c| c.as_ptr()).collect();
            argv.push(std::ptr::null());
            let mut vars = Vec::with_capacity(env.len());
            for (k, v) in env {
                vars.push(CString::new(format!("{k}={v}")).ok()?);
            }
            let mut envp: Vec<*const c_char> = vars.iter().map(|c| c.as_ptr()).collect();
            envp.push(std::ptr::null());
            let mut attr: libc::posix_spawnattr_t = std::ptr::null_mut();
            // SAFETY: plain libc calls on a local attribute object; on any
            // failure it is destroyed and the plain exec stays.
            unsafe {
                if libc::posix_spawnattr_init(&raw mut attr) != 0 {
                    return None;
                }
                let flags = libc::c_short::try_from(libc::POSIX_SPAWN_SETEXEC).ok();
                if flags.is_none_or(|f| libc::posix_spawnattr_setflags(&raw mut attr, f) != 0)
                    || responsibility_spawnattrs_setdisclaim(&raw mut attr, 1) != 0
                {
                    libc::posix_spawnattr_destroy(&raw mut attr);
                    return None;
                }
            }
            Some(Self {
                programa,
                _args: args,
                argv,
                _vars: vars,
                envp,
                attr,
            })
        }
    }

    pub(super) fn responsable_propio(cmd: &mut std::process::Command, env: &[(String, String)]) {
        let Some(exec) = Exec::nuevo(cmd, env) else {
            return;
        };
        // SAFETY: the closure only calls `posix_spawnp`, which with
        // `POSIX_SPAWN_SETEXEC` replaces the image like `execvp` (async-
        // signal-safe use after fork); std has already applied cwd, the
        // process group and stdio. On failure it returns and std's own exec
        // runs.
        unsafe {
            cmd.pre_exec(move || {
                let mut pid: libc::pid_t = 0;
                libc::posix_spawnp(
                    &raw mut pid,
                    exec.programa.as_ptr(),
                    std::ptr::null(),
                    &raw const exec.attr,
                    exec.argv.as_ptr().cast::<*mut c_char>(),
                    exec.envp.as_ptr().cast::<*mut c_char>(),
                );
                Ok(())
            });
        }
    }
}

/// Whether `pid` still exists (zombies count as alive: their parent has not
/// reaped them yet, so the tree is not gone).
///
/// The one rule: `pid <= 0` is never alive (`kill(0)` would signal the
/// caller's own process group, so 0 always "exists"); `kill(pid, None)`
/// succeeding means alive; `EPERM` also means alive (the process exists,
/// it just belongs to another user); any other error means dead.
#[must_use]
pub fn viva(pid: i32) -> bool {
    #[cfg(unix)]
    {
        if pid <= 0 {
            return false;
        }
        let existe = match kill(Pid::from_raw(pid), None) {
            Ok(()) => true,
            Err(nix::errno::Errno::EPERM) => true,
            Err(_) => false,
        };
        // A zombie still answers `kill -0` until its parent reaps it, but
        // it runs nothing: a dev that died unreaped is not alive.
        existe && !zombi(pid)
    }
    #[cfg(windows)]
    {
        windows::viva(pid)
    }
}

/// Has `pid` exited and is it only waiting for its parent to reap it?
/// macOS: libproc has no entry for a zombie, so a pid that `kill -0` still
/// finds but `proc_pidinfo` answers with `ESRCH` is one. Any other failure
/// (another user's process: `EPERM`) is not read as a zombie.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn zombi(pid: i32) -> bool {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let tam = i32::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).unwrap_or(i32::MAX);
    // SAFETY: a read-only libproc query that writes at most `tam` bytes
    // into the zeroed buffer it is given.
    let n = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            tam,
        )
    };
    n <= 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

/// Linux: the state letter of `/proc/<pid>/stat` is `Z`.
#[cfg(all(unix, not(target_os = "macos")))]
fn zombi(pid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|s| {
            s.rsplit_once(')')
                .map(|(_, resto)| resto.trim_start().starts_with('Z'))
        })
        .unwrap_or(false)
}

/// Start time of `pid` (epoch seconds), the token that tells one process
/// from a later one reusing its pid. `None` when the process table cannot
/// be read, the pid is not in it, or the platform gives no start time.
#[must_use]
pub fn inicio(pid: u32) -> Option<u64> {
    if pid <= 1 {
        return None;
    }
    inicio_leido(pid)?.filter(|t| *t > 0)
}

/// Start time of the one process `pid`, read without listing the machine:
/// the motor asks it for every recorded process on every pass. Outer `None`
/// when processes cannot be read at all (not even this one), inner `None`
/// when `pid` is not a process.
fn inicio_leido(pid: u32) -> Option<Option<u64>> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let (pid, propio) = (Pid::from_u32(pid), Pid::from_u32(std::process::id()));
    let mut sistema = System::new().ok()?;
    sistema.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid, propio]),
        false,
        ProcessRefreshKind::nothing().without_tasks(),
    );
    sistema.process(propio)?;
    Some(
        sistema
            .process(pid)
            .filter(|p| es_proceso(p))
            .map(sysinfo::Process::start_time),
    )
}

/// What the live table says about the process recorded as started at
/// `desde`, given the start time read now for its pid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Identidad {
    /// Same start time: the recorded process.
    Misma,
    /// Another start time, or recorded before the machine booted: a reused
    /// pid, the recorded process is gone.
    Otra,
    /// The start time cannot be read (another user's process on macOS):
    /// nothing proves it is the recorded one.
    Ilegible,
}

/// Slack for the boot time read back from the clock: a clock correction
/// after boot moves it by seconds, never by minutes.
const DERIVA_ARRANQUE: u64 = 120;

/// Boot time of this machine, epoch seconds; `None` when unknown.
fn arranque() -> Option<u64> {
    sysinfo::System::boot_time().ok().filter(|t| *t > 0)
}

/// [`Identidad`] of a process recorded at `desde`, whose pid now reads
/// `actual` as its start time (`None` unreadable), on a machine booted at
/// `arranque`. Nothing recorded before the boot survives it.
fn identidad(desde: u64, actual: Option<u64>, arranque: Option<u64>) -> Identidad {
    if desde > 0 && arranque.is_some_and(|b| desde.saturating_add(DERIVA_ARRANQUE) < b) {
        return Identidad::Otra;
    }
    match actual.filter(|t| *t > 0) {
        Some(t) if desde > 0 && t == desde => Identidad::Misma,
        Some(_) => Identidad::Otra,
        None => Identidad::Ilegible,
    }
}

/// Whether the process recorded as `pid` started at `desde` still runs:
/// the pid is alive and it is not provably another process (another start
/// time, or recorded before the boot). An unreadable start time keeps the
/// live pid (fail-closed: never declare a running dev dead); a stop uses
/// the strict reading instead ([`terminar_identidad`]).
#[must_use]
pub fn sigue(pid: u32, desde: u64) -> bool {
    i32::try_from(pid).is_ok_and(viva)
        && identidad(desde, inicio(pid), arranque()) != Identidad::Otra
}

/// Whether the live `pid` is provably the process recorded at `desde`:
/// alive, with that same start time readable now. `None` when the process
/// table cannot be read. The reading a signal needs: a pid whose identity
/// cannot be proven is never treated as the recorded process.
fn es_el_registrado(pid: u32, desde: u64) -> Option<bool> {
    if pid <= 1 || !i32::try_from(pid).is_ok_and(viva) {
        return Some(false);
    }
    Some(identidad(desde, inicio_leido(pid)?, arranque()) == Identidad::Misma)
}

/// [`viva`] for a `u64` pid; out of `i32` range reads as dead.
#[must_use]
pub fn viva_u64(pid: u64) -> bool {
    i32::try_from(pid).is_ok_and(viva)
}

/// [`viva`] for an `i64` pid; out of `i32` range reads as dead.
#[must_use]
pub fn viva_i64(pid: i64) -> bool {
    i32::try_from(pid).is_ok_and(viva)
}

/// Owner fields of a gate row, in the order the old readers used them.
/// The retry rules (`relay-gate/src/cola_reintento.rs::NO_HEREDA`) drop
/// exactly these entries by importing this constant.
pub const CAMPOS_DUENO: [&str; 2] = ["dueno", "drenador"];

/// Liveness of a gate row's recorded owners (NR-FILA-SIN-DUENO-UNICA): the
/// one rule for «this row has no live owner», shared by the gate step's
/// rescue and the panel instead of each writing its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Duenos {
    /// At least one recorded owner pid is still alive.
    Vivo,
    /// Every recorded owner pid is dead.
    Muertos,
    /// No owner pid recorded at all: missing or non-integer fields.
    SinPid,
}

/// Owner liveness of a gate row through [`viva_i64`]: any live recorded pid
/// reads [`Duenos::Vivo`]; integer pids all dead read [`Duenos::Muertos`];
/// no integer pid in [`CAMPOS_DUENO`] reads [`Duenos::SinPid`].
/// Non-integer fields are ignored, never evidence.
#[must_use]
pub fn duenos(fila: &Value) -> Duenos {
    let mut hay = false;
    for campo in CAMPOS_DUENO {
        let Some(pid) = fila.get(campo).and_then(Value::as_i64) else {
            continue;
        };
        let Ok(pid) = i32::try_from(pid) else {
            continue;
        };
        hay = true;
        if viva_i64(i64::from(pid)) {
            return Duenos::Vivo;
        }
    }
    if hay {
        Duenos::Muertos
    } else {
        Duenos::SinPid
    }
}

/// Where the proof that a process tree is gone comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fuente {
    /// The tree exited while we watched it, after the soft signal.
    SalidaObservada,
    /// Nothing of the tree was in the process table at the snapshot or at
    /// the final read.
    Ausente,
    /// The hard kill was delivered and the same identities were confirmed
    /// gone afterwards.
    Confirmada,
}

/// Outcome of [`terminar_arbol`]: proof of exit, or the reason there is
/// none. A caller that accepts [`Detencion::SinPrueba`] must say so: the
/// tree may still run.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detencion {
    /// Every process of the snapshot is gone, with where the proof came from.
    Probada(Fuente),
    /// Something of the snapshot may still run; the reason says what.
    SinPrueba(String),
}

impl Detencion {
    /// Whether the tree is provably gone.
    #[must_use]
    pub fn es_probada(&self) -> bool {
        matches!(self, Self::Probada(_))
    }

    /// The proof source, when there is one.
    #[must_use]
    pub fn fuente(&self) -> Option<Fuente> {
        match self {
            Self::Probada(fuente) => Some(*fuente),
            Self::SinPrueba(_) => None,
        }
    }

    /// Why the stop could not be proven, when it could not.
    #[must_use]
    pub fn razon(&self) -> Option<&str> {
        match self {
            Self::Probada(_) => None,
            Self::SinPrueba(razon) => Some(razon),
        }
    }
}

/// One process row of the tree snapshot: the identity a signal is checked
/// against. A later process reusing `pid` has another `inicio`, so it is
/// never mistaken for this one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fila {
    pid: i32,
    ppid: i32,
    inicio: u64,
    pgid: i32,
    zombi: bool,
}

/// What kind of signal the sweep sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Senal {
    Suave,
    Dura,
}

/// Timing of one sweep; constants outside, short values in the tests.
#[derive(Debug, Clone, Copy)]
struct Limites {
    gracia: Duration,
    paso: Duration,
    limite: Duration,
}

impl Limites {
    const REALES: Self = Self {
        gracia: GRACIA,
        paso: PASO,
        limite: LIMITE_KILL,
    };
}

/// Process group of `pid`; 0 when unreadable (then only pid and start time
/// identify it, never wider).
#[cfg(unix)]
fn pgid_de(pid: i32) -> i32 {
    nix::unistd::getpgid(Some(Pid::from_raw(pid))).map_or(0, |p| p.as_raw())
}

/// Process group of `pid`; 0 when unreadable (then only pid and start time
/// identify it, never wider).
#[cfg(windows)]
fn pgid_de(_pid: i32) -> i32 {
    0
}

/// Is this row a process? On Linux a row can also be a thread (one asked by
/// its own id, or a kernel one), with the command line of its process: read
/// as processes, one motor counted as dozens. Always true elsewhere.
fn es_proceso(p: &sysinfo::Process) -> bool {
    p.thread_kind().is_none()
}

/// The whole table with the identity fields of the sweep, one cheap
/// snapshot. `None` when it cannot be read.
#[cfg(unix)]
fn foto_de_tabla() -> Option<Vec<Fila>> {
    use sysinfo::{ProcessRefreshKind, RefreshKind, System};
    let sistema = System::new_with_specifics(
        RefreshKind::nothing().with_processes(ProcessRefreshKind::nothing().without_tasks()),
    )
    .ok()?;
    let filas: Vec<Fila> = sistema
        .processes()
        .values()
        .filter(|p| es_proceso(p))
        .filter_map(|p| {
            let pid = i32::try_from(p.pid().as_u32()).ok()?;
            Some(Fila {
                pid,
                ppid: p
                    .parent()
                    .and_then(|ppid| i32::try_from(ppid.as_u32()).ok())
                    .unwrap_or(0),
                inicio: p.start_time(),
                pgid: pgid_de(pid),
                zombi: p.status() == sysinfo::ProcessStatus::Zombie,
            })
        })
        .collect();
    (!filas.is_empty()).then_some(filas)
}

/// The whole table with the identity fields of the sweep (Windows has no
/// process groups: `pgid` stays 0).
#[cfg(windows)]
fn foto_de_tabla() -> Option<Vec<Fila>> {
    listar().map(|tabla| {
        tabla
            .into_iter()
            .filter_map(|p| {
                Some(Fila {
                    pid: i32::try_from(p.pid).ok()?,
                    ppid: i32::try_from(p.ppid).unwrap_or(0),
                    inicio: p.start_time,
                    pgid: 0,
                    zombi: p.zombie,
                })
            })
            .collect()
    })
}

/// `raiz` plus its descendants in one snapshot (ppid walk, cycle-safe),
/// keeping the snapshot rows.
fn arbol_de_filas(raiz: i32, tabla: &[Fila]) -> Vec<Fila> {
    let mut hijos: HashMap<i32, Vec<&Fila>> = HashMap::new();
    for fila in tabla {
        hijos.entry(fila.ppid).or_default().push(fila);
    }
    let mut vistos: HashSet<i32> = HashSet::from([raiz]);
    let mut cola = vec![raiz];
    let mut pids = Vec::new();
    while let Some(actual) = cola.pop() {
        if let Some(mas) = hijos.get(&actual) {
            for fila in mas {
                if vistos.insert(fila.pid) {
                    pids.push(fila.pid);
                    cola.push(fila.pid);
                }
            }
        }
    }
    std::iter::once(raiz)
        .chain(pids)
        .filter_map(|pid| tabla.iter().find(|f| f.pid == pid).copied())
        .collect()
}

/// Whether `actual` is still the process `foto` saw: same pid, same start
/// time and same process group. A reused pid is another process, so it
/// reads as gone (and never receives a signal); an unreadable start time
/// (0) never matches, so an unidentified pid is never killed.
fn misma_identidad(foto: &Fila, actual: &Fila) -> bool {
    foto.inicio != 0
        && foto.pid == actual.pid
        && foto.inicio == actual.inicio
        && foto.pgid == actual.pgid
}

/// The tree members of `conocidos` still running as the same process, in
/// `actual`.
fn vivos(conocidos: &[Fila], actual: &[Fila]) -> Vec<Fila> {
    conocidos
        .iter()
        .filter(|foto| actual.iter().any(|a| !a.zombi && misma_identidad(foto, a)))
        .copied()
        .collect()
}

/// Ends the whole tree: a soft signal to every descendant and the root,
/// then the hard kill to whoever still runs as the same process past
/// [`GRACIA`]. The table is photographed before the root is signalled; a
/// later process that merely reused a pid (another start time or process
/// group) is never signalled and never read as alive. A fresh scan each
/// round covers children spawned after the first signal.
///
/// Returns the proof: [`Detencion::Probada`] when the photographed identity
/// is gone, [`Detencion::SinPrueba`] when the table cannot be read or an
/// identity outlives the kill limit.
///
/// Soft is SIGTERM / hard is SIGKILL on unix; soft is a console break /
/// hard is `TerminateProcess` on Windows.
pub fn terminar_arbol(raiz: i32) -> Detencion {
    terminar_arbol_con(
        raiz,
        Limites::REALES,
        &foto_de_tabla,
        &|pid, clase| match clase {
            Senal::Suave => suave(pid),
            Senal::Dura => {
                fuerte(pid);
            }
        },
    )
}

/// [`terminar_arbol`] for a process recorded as `pid` at `inicio`. Only a
/// pid provably still that process (alive, same start time, started after
/// the boot) is signalled; any other pid, a reused one or one whose start
/// time cannot be read (a recycled pid held by another user's daemon after
/// a reboot), is not the recorded process, so it reads as gone and gets no
/// signal. The same identity is checked again after the sweep: a `Probada`
/// never covers a process that still runs.
pub fn terminar_identidad(pid: u32, inicio: u64) -> Detencion {
    match es_el_registrado(pid, inicio) {
        None => {
            return Detencion::SinPrueba("no se pudo leer la tabla de procesos".to_string());
        }
        Some(false) => return Detencion::Probada(Fuente::Ausente),
        Some(true) => {}
    }
    let Ok(pid32) = i32::try_from(pid) else {
        return Detencion::SinPrueba(format!("el pid {pid} no cabe en una señal"));
    };
    let detencion = terminar_arbol(pid32);
    if detencion.es_probada() && es_el_registrado(pid, inicio) != Some(false) {
        return Detencion::SinPrueba(format!(
            "el proceso {pid} sigue vivo con la misma hora de inicio tras terminar su árbol"
        ));
    }
    detencion
}

/// [`terminar_arbol`] over an injected table and signal (tests drive a
/// reused pid without touching real processes).
fn terminar_arbol_con(
    raiz: i32,
    limites: Limites,
    tabla: &dyn Fn() -> Option<Vec<Fila>>,
    senal: &dyn Fn(i32, Senal),
) -> Detencion {
    if raiz <= 0 {
        return Detencion::Probada(Fuente::Ausente);
    }
    let Some(inicial) = tabla() else {
        return Detencion::SinPrueba("no se pudo leer la tabla de procesos".to_string());
    };
    let mut conocidos = arbol_de_filas(raiz, &inicial);
    if vivos(&conocidos, &inicial).is_empty() {
        return Detencion::Probada(Fuente::Ausente);
    }
    for fila in vivos(&conocidos, &inicial) {
        senal(fila.pid, Senal::Suave);
    }
    let termino = Instant::now() + limites.gracia;
    let mut mato = false;
    loop {
        std::thread::sleep(limites.paso);
        let Some(actual) = tabla() else {
            return Detencion::SinPrueba("la tabla de procesos dejó de leerse".to_string());
        };
        for fila in arbol_de_filas(raiz, &actual) {
            if !conocidos.iter().any(|k| k.pid == fila.pid) {
                conocidos.push(fila);
            }
        }
        let siguen = vivos(&conocidos, &actual);
        if siguen.is_empty() {
            return Detencion::Probada(if mato {
                Fuente::Confirmada
            } else {
                Fuente::SalidaObservada
            });
        }
        if Instant::now() >= termino {
            for fila in &siguen {
                senal(fila.pid, Senal::Dura);
            }
            mato = true;
            if Instant::now() >= termino + limites.limite {
                // Final re-read: the proof is the last table, never the
                // intent of the kill.
                let Some(final_tabla) = tabla() else {
                    return Detencion::SinPrueba("la tabla de procesos dejó de leerse".to_string());
                };
                let quedan: Vec<i32> = vivos(&conocidos, &final_tabla)
                    .iter()
                    .map(|f| f.pid)
                    .collect();
                return if quedan.is_empty() {
                    Detencion::Probada(Fuente::Confirmada)
                } else {
                    Detencion::SinPrueba(format!(
                        "siguen vivos {quedan:?} tras SIGKILL; revisa a mano"
                    ))
                };
            }
        } else {
            for fila in &siguen {
                senal(fila.pid, Senal::Suave);
            }
        }
    }
}

/// Soft signal of [`terminar_arbol`]: SIGTERM on unix, console break on Windows.
#[cfg(unix)]
fn suave(pid: i32) {
    senal(pid, Signal::SIGTERM);
}

/// Soft signal of [`terminar_arbol`] on Windows: none (see [`senal_suave`]);
/// the hard kill that follows ends the tree.
#[cfg(windows)]
fn suave(_pid: i32) {}

/// Hard kill of [`terminar_arbol`]: SIGKILL on unix, `TerminateProcess` on Windows.
#[cfg(unix)]
fn fuerte(pid: i32) {
    senal(pid, Signal::SIGKILL);
}

/// Hard kill of [`terminar_arbol`] on Windows.
#[cfg(windows)]
fn fuerte(pid: i32) {
    windows::terminar(pid);
}

/// Detached child launch without zombies (MOTOR-EFICIENTE): hands the
/// spawned child to a thread that waits for it, so a finished child never
/// lingers as `<defunct>`. Spawn-side companion of [`terminar_arbol`],
/// which reaps from the kill side.
use std::io;
use std::process::Command;

/// Spawns `cmd` detached and returns the child pid.
///
/// Detaches through [`detach`] first (own group on unix, new console group
/// on Windows), so the caller no longer sets that up itself. On Windows the
/// child also joins a kill-on-close job held by the reaper thread, so
/// orphans die with the launcher. A thread takes the
/// [`Child`](std::process::Child) and waits for it, so a finished child
/// never lingers as a zombie. The caller keeps owning stdio and the
/// environment; this owns detachment, the job and the wait.
pub fn soltar(cmd: &mut Command) -> io::Result<u32> {
    #[cfg(windows)]
    use windows_sys::Win32::Foundation::HANDLE;
    detach(cmd);
    let mut hijo = cmd.spawn()?;
    let pid = hijo.id();
    // A raw handle is not `Send`; cross the thread boundary as an address
    // and cast back when the reaped child releases its job.
    #[cfg(windows)]
    let trabajo = windows::trabajo_para(&hijo).map(|h| h as usize);
    std::thread::spawn(move || {
        let _ = hijo.wait();
        #[cfg(windows)]
        if let Some(trabajo) = trabajo {
            windows::cerrar_trabajo(trabajo as HANDLE);
        }
    });
    Ok(pid)
}

/// Holds the whole tree of a waited child: on Windows a kill-on-close job,
/// so dropping this ends every descendant, also one whose parent already
/// exited (a Git Bash background job), which the parent walk of
/// [`terminar_arbol`] cannot find. On unix it holds nothing: the walk is
/// enough there.
#[must_use]
pub struct ArbolRetenido {
    #[cfg(windows)]
    trabajo: Option<windows_sys::Win32::Foundation::HANDLE>,
}

/// Takes the tree of `hijo`; call it right after the spawn, before the
/// child has time to start others.
pub fn retener_arbol(hijo: &std::process::Child) -> ArbolRetenido {
    #[cfg(not(windows))]
    let _ = hijo;
    ArbolRetenido {
        #[cfg(windows)]
        trabajo: windows::trabajo_para(hijo),
    }
}

impl Drop for ArbolRetenido {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Some(trabajo) = self.trabajo.take() {
            windows::cerrar_trabajo(trabajo);
        }
    }
}

/// Parent pid of this process: the `ppid` the cost rows record.
///
/// Unix reads it from the OS; Windows walks the ToolHelp table for its own
/// entry, falling back to its own pid when the snapshot is unreadable (the
/// same shape the callers used before).
#[must_use]
pub fn padre() -> u32 {
    #[cfg(unix)]
    {
        std::os::unix::process::parent_id()
    }
    #[cfg(windows)]
    {
        windows::padre_propio()
    }
}

/// CPU time plus peak memory of one wait scope: this process or the children
/// it already reaped. Unix reads `getrusage`; Windows reads its own times
/// and peak working set (reaped children have no accounting there: zeros).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Uso {
    /// User plus system CPU time, in milliseconds.
    pub cpu_ms: f64,
    /// Peak resident set in MB; `None` when unreadable.
    pub rss_mb: Option<f64>,
}

/// [`Uso`] of this process (`RUSAGE_SELF` on unix; times plus peak working
/// set on Windows). Never fails: unreadable reads as zeros.
#[must_use]
pub fn uso_propio() -> Uso {
    #[cfg(unix)]
    {
        uso_de(nix::sys::resource::UsageWho::RUSAGE_SELF)
    }
    #[cfg(windows)]
    {
        windows::uso_propio()
    }
}

/// [`Uso`] of the reaped children (`RUSAGE_CHILDREN` on unix; zeros on
/// Windows, where children have no accounting). Never fails.
#[must_use]
pub fn uso_hijos() -> Uso {
    #[cfg(unix)]
    {
        uso_de(nix::sys::resource::UsageWho::RUSAGE_CHILDREN)
    }
    #[cfg(windows)]
    {
        Uso {
            cpu_ms: 0.0,
            rss_mb: None,
        }
    }
}

/// The unix wait-scope read behind [`uso_propio`] and [`uso_hijos`].
#[cfg(unix)]
fn uso_de(quien: nix::sys::resource::UsageWho) -> Uso {
    let ms =
        |tv: nix::sys::time::TimeVal| tv.tv_sec() as f64 * 1000.0 + tv.tv_usec() as f64 / 1000.0;
    nix::sys::resource::getrusage(quien).map_or(
        Uso {
            cpu_ms: 0.0,
            rss_mb: None,
        },
        |u| {
            // `max_rss` is bytes on macOS, kilobytes elsewhere.
            let mb = if cfg!(target_os = "macos") {
                u.max_rss() as f64 / 1024.0 / 1024.0
            } else {
                u.max_rss() as f64 / 1024.0
            };
            Uso {
                cpu_ms: ms(u.user_time()) + ms(u.system_time()),
                rss_mb: Some(mb),
            }
        },
    )
}

/// The kernel resolves a cwd on unix; Windows reports it as the process was
/// given it (`RUNNER~1`), so it is resolved here to compare with
/// [`crate::fs::canonical`] paths. A directory in use must never read as free.
fn cwd_resuelto(cwd: &std::path::Path) -> std::path::PathBuf {
    if cfg!(windows) {
        crate::fs::canonical(cwd).unwrap_or_else(|_| cwd.to_path_buf())
    } else {
        cwd.to_path_buf()
    }
}

/// One process row of a [`listar`] snapshot. Fields the platform or the
/// owning user does not expose read as empty/zero (a foreign process's cwd
/// or environ on macOS, for instance): the row exists, that field does not.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcesoInfo {
    /// Process id.
    pub pid: u32,
    /// Parent process id; 0 when there is none or it is unreadable.
    pub ppid: u32,
    /// Executable name as the kernel reports it.
    pub name: String,
    /// Executable path; empty when unreadable.
    pub exe: std::path::PathBuf,
    /// Argument vector as the platform hands it over (argv[0] first).
    pub cmdline: Vec<String>,
    /// Working directory, resolved; empty when unreadable.
    pub cwd: std::path::PathBuf,
    /// Environment entries (`KEY=value`); empty when the platform or the
    /// owning user does not expose them.
    pub environ: Vec<String>,
    /// CPU usage percent since the previous [`listar_con_cpu`] of this
    /// process; 0 when the platform cannot tell. `None` in a [`listar`]
    /// row, which does not measure it.
    pub cpu_percent: Option<f32>,
    /// Resident memory, in bytes.
    pub rss_bytes: u64,
    /// Start time, epoch seconds; 0 when unreadable.
    pub start_time: u64,
    /// Terminated but not yet reaped by its parent.
    pub zombie: bool,
}

impl ProcesoInfo {
    /// The argument vector as one command line (the shape every `ps`
    /// command-column reader matched against). Falls back to the
    /// executable name when the platform hands over no argv.
    #[must_use]
    pub fn command_line(&self) -> String {
        if self.cmdline.is_empty() {
            self.name.clone()
        } else {
            self.cmdline.join(" ")
        }
    }
}

/// Process-wide `sysinfo` handle behind [`listar_con_cpu`]: kept between
/// calls so CPU percentages are computed against the previous snapshot (the
/// panel reads it on a slow cadence and gets real numbers). [`listar`] never
/// touches it: on Linux a refresh without CPU still moves the times of each
/// process, and the next percentage would come out too low.
static SISTEMA: std::sync::Mutex<Option<sysinfo::System>> = std::sync::Mutex::new(None);

/// Every process on the machine, one `sysinfo` snapshot (`listar`): pid,
/// ppid, name, exe, argv, cwd, environ, RSS and start time per row.
/// CPU is not measured: it needs a wait that most callers have no use for
/// ([`listar_con_cpu`]).
/// `None` when the table itself cannot be read (empty snapshot or this
/// process missing from it): callers map that to their own fail-closed or
/// proceed-without behaviour, the primitive only says whether the data
/// exists. Fields a platform does not expose per process (another user's
/// cwd/environ on macOS) read empty on their row, never as missing rows.
#[must_use]
pub fn listar() -> Option<Vec<ProcesoInfo>> {
    fotografiar(&mut None, false)
}

/// [`listar`] with the CPU percent of every row. The first call in a process
/// waits `sysinfo::MINIMUM_CPU_UPDATE_INTERVAL` to have something to compare
/// against; later calls measure since the previous one.
#[must_use]
pub fn listar_con_cpu() -> Option<Vec<ProcesoInfo>> {
    fotografiar(&mut *SISTEMA.lock().ok()?, true)
}

/// One snapshot through `manejador`, created when empty. A new handle has no
/// CPU baseline: with `con_cpu` it takes one first, which waits.
fn fotografiar(manejador: &mut Option<sysinfo::System>, con_cpu: bool) -> Option<Vec<ProcesoInfo>> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    // Without tasks: on Linux the default also opens every thread of every
    // process, thousands of files per snapshot whose rows nobody reads.
    let numeros = ProcessRefreshKind::nothing().without_tasks().with_memory();
    let numeros = if con_cpu { numeros.with_cpu() } else { numeros };
    let todo = numeros
        .with_cwd(UpdateKind::Always)
        .with_environ(UpdateKind::Always)
        .with_cmd(UpdateKind::Always)
        .with_exe(UpdateKind::Always);
    let refrescar = |sistema: &mut System, clase: ProcessRefreshKind| {
        sistema.refresh_processes_specifics(ProcessesToUpdate::All, true, clase);
    };
    let texto = |t: &std::ffi::OsStr| t.to_string_lossy().into_owned();
    let recien_creado = manejador.is_none();
    if recien_creado {
        *manejador = Some(System::new().ok()?);
    }
    let sistema = manejador.as_mut()?;
    if recien_creado && con_cpu {
        // cpu_usage is the delta between two snapshots, and the first one
        // only seeds each process baseline: the next refresh still reads 0.
        // Refresh twice, wait the minimum interval and refresh again, so the
        // first call in a process reports real CPU. Later calls have their
        // baseline and refresh right away.
        refrescar(sistema, numeros);
        refrescar(sistema, numeros);
        std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
    }
    refrescar(sistema, todo);
    let propio = std::process::id();
    let procesos = sistema.processes();
    if procesos.is_empty() || !procesos.values().any(|p| p.pid().as_u32() == propio) {
        return None;
    }
    Some(
        procesos
            .values()
            .filter(|p| es_proceso(p))
            .map(|p| ProcesoInfo {
                pid: p.pid().as_u32(),
                ppid: p.parent().map_or(0, |pp| pp.as_u32()),
                name: texto(p.name()),
                exe: p
                    .exe()
                    .map_or_else(std::path::PathBuf::new, std::path::Path::to_path_buf),
                cmdline: p.cmd().iter().map(|a| texto(a)).collect(),
                cwd: p.cwd().map_or_else(std::path::PathBuf::new, cwd_resuelto),
                environ: p.environ().iter().map(|a| texto(a)).collect(),
                cpu_percent: con_cpu.then(|| p.cpu_usage()),
                rss_bytes: p.memory(),
                start_time: p.start_time(),
                zombie: p.status() == sysinfo::ProcessStatus::Zombie,
            })
            .collect(),
    )
}

/// Pids with a file open under `dir`. `sysinfo` exposes no open-file paths
/// (only counts), so this always answers `None` («no data»): callers that
/// guard a directory proceed on their remaining probes (cwd, environment)
/// instead of treating the missing probe as a failure.
#[must_use]
pub fn pids_con_archivos_bajo(dir: &std::path::Path) -> Option<Vec<u32>> {
    let _ = dir;
    None
}

/// `pid` and its ancestors in one snapshot, nearest first: the chain a
/// sweep must never signal. Stops above pid 1 (init/launchd is never an
/// ancestor worth naming) and on a cycle (a corrupt or racing table).
#[must_use]
pub fn ancestros(tabla: &[ProcesoInfo], pid: u32) -> Vec<u32> {
    let padres: HashMap<u32, u32> = tabla.iter().map(|p| (p.pid, p.ppid)).collect();
    let mut cadena = vec![pid];
    let mut actual = pid;
    while let Some(&ppid) = padres.get(&actual) {
        if ppid <= 1 || cadena.contains(&ppid) {
            break;
        }
        cadena.push(ppid);
        actual = ppid;
    }
    cadena
}

/// Hard signal to one process: SIGKILL on unix, `TerminateProcess` on
/// Windows. Returns whether the kill was delivered.
pub fn senal_dura(pid: i32) -> bool {
    #[cfg(unix)]
    {
        pid > 0 && kill(Pid::from_raw(pid), Signal::SIGKILL).is_ok()
    }
    #[cfg(windows)]
    {
        windows::terminar_seguro(pid)
    }
}

/// Replaces the current image with `programa args` (unix `exec`): the motor
/// re-runs its fresh binary in place. Only returns when the replacement
/// failed (unix) or is unsupported (elsewhere): the caller logs and exits,
/// and its supervisor starts the new binary.
pub fn reemplazar(programa: &std::path::Path, args: &[&str]) -> std::io::Error {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Command::new(programa).args(args).exec()
    }
    #[cfg(not(unix))]
    {
        let _ = (programa, args);
        std::io::Error::new(std::io::ErrorKind::Unsupported, "sin exec fuera de unix")
    }
}

/// The shell every `sh -c` caller runs through: the single owner of
/// "where is `sh`". On unix it is always `/bin/sh`. On Windows, in order:
/// `AGENT_RELAY_SH` (an explicit override, trusted as-is), the `sh.exe` of
/// Git for Windows next to a `git.exe` on the PATH (`<git>/../bin/sh.exe`),
/// then a `sh.exe` on the PATH itself. When nothing is found the error says
/// how to install Git for Windows, whose Git Bash provides the shell.
pub fn shell() -> Result<std::path::PathBuf, String> {
    #[cfg(unix)]
    {
        Ok(std::path::PathBuf::from("/bin/sh"))
    }
    #[cfg(windows)]
    {
        shell_windows()
    }
    #[cfg(not(any(unix, windows)))]
    {
        Err("shell() is not supported on this platform: no sh location is known".to_string())
    }
}

/// Windows half of [`shell`]: `AGENT_RELAY_SH`, then the `sh.exe` beside a
/// PATH `git.exe` (`<root>/cmd/git.exe` -> `<root>/bin/sh.exe`), then a
/// `sh.exe` on the PATH itself.
#[cfg(windows)]
fn shell_windows() -> Result<std::path::PathBuf, String> {
    if let Ok(override_path) = std::env::var("AGENT_RELAY_SH") {
        let override_path = override_path.trim();
        if !override_path.is_empty() {
            return Ok(std::path::PathBuf::from(override_path));
        }
    }
    let dirs: Vec<std::path::PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    for dir in &dirs {
        let git = dir.join("git.exe");
        if git.is_file() {
            if let Some(root) = git.parent().and_then(|cmd| cmd.parent()) {
                let candidate = root.join("bin").join("sh.exe");
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }
    for dir in &dirs {
        let candidate = dir.join("sh.exe");
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err(
        "no shell found: relay runs its shell commands through `sh -c`, which Windows \
         does not ship. Install Git for Windows from https://git-scm.com/download/win \
         (its Git Bash provides sh.exe next to git.exe), or set AGENT_RELAY_SH to the \
         full path of a sh.exe"
            .to_string(),
    )
}

/// Free bytes available to the caller on the volume of `path` (`statvfs`
/// on unix; `None` elsewhere or when the volume cannot be read).
/// Fail-open: callers map `None` to infinity, so an unreadable disk never
/// blocks or alarms. The single owner of the `statvfs` syscall: `fs.rs`
/// and the disk notice read through here, never `nix::` directly.
#[must_use]
pub fn filesystem_free_bytes(path: &std::path::Path) -> Option<u64> {
    #[cfg(unix)]
    {
        nix::sys::statvfs::statvfs(path).ok().map(|v| {
            u64::try_from((v.blocks_available() as u128).saturating_mul(v.fragment_size() as u128))
                .unwrap_or(u64::MAX)
        })
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// Non-blocking reap of own child `pid` (`waitpid` with `WNOHANG` on unix;
/// a no-op elsewhere). Best-effort: every error is ignored (a pid that was
/// never our child, or one already reaped, is not evidence). The single
/// owner of `waitpid`, so the sleep hold never names `nix::` directly.
pub fn reap_child(pid: i32) {
    #[cfg(unix)]
    {
        if pid > 0 {
            let _ = nix::sys::wait::waitpid(
                nix::unistd::Pid::from_raw(pid),
                Some(nix::sys::wait::WaitPidFlag::WNOHANG),
            );
        }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
    }
}

/// Takes over every child this process already has when it starts: reaps
/// the finished ones and waits, each on its own thread, for the live ones;
/// returns how many it took. After an `exec` ([`reemplazar`]) the children
/// spawned by the old image are still ours but the threads [`soltar`] left
/// waiting for them are gone, so each would stay a zombie when it exits.
/// Call it once at start, before spawning anything: a child someone else
/// waits for must not be taken. A no-op off unix, where a finished child
/// leaves no zombie.
pub fn adopt_children() -> usize {
    #[cfg(unix)]
    {
        use nix::sys::wait::{waitpid, WaitPidFlag, WaitStatus};
        let mut cosechados = 0;
        while let Ok(estado) = waitpid(None, Some(WaitPidFlag::WNOHANG)) {
            if estado == WaitStatus::StillAlive {
                break;
            }
            cosechados += 1;
        }
        let propio = std::process::id();
        let hijos: Vec<u32> = listar()
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p.ppid == propio && p.pid != propio)
            .map(|p| p.pid)
            .collect();
        for &pid in &hijos {
            std::thread::spawn(move || {
                let _ = waitpid(nix::unistd::Pid::from_raw(pid as i32), None);
            });
        }
        cosechados + hijos.len()
    }
    #[cfg(not(unix))]
    {
        0
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::{
        duenos, identidad, misma_identidad, soltar, terminar_arbol_con, viva, viva_i64, viva_u64,
        Detencion, Duenos, Fila, Fuente, Identidad, Limites, Senal, CAMPOS_DUENO, DERIVA_ARRANQUE,
    };
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    /// Whether `pid` still exists (`kill -0` semantics through the `kill`
    /// binary, so this needs no extra dependency).
    #[cfg(unix)]
    fn vivo(pid: u32) -> bool {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|estado| estado.success())
    }

    #[test]
    #[cfg(unix)]
    fn an_unreaped_dead_child_is_not_alive() {
        let mut hijo = Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .stdin(Stdio::null())
            .spawn()
            .expect("spawns");
        let pid = i32::try_from(hijo.id()).unwrap();
        let limite = Instant::now() + Duration::from_secs(5);
        while viva(pid) && Instant::now() < limite {
            std::thread::sleep(Duration::from_millis(20));
        }
        // Still unreaped: `kill -0` alone would call it alive.
        assert!(vivo(hijo.id()), "the zombie still answers kill -0");
        assert!(!viva(pid), "a zombie is not a live process");
        hijo.wait().unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn reaps_the_finished_child() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "exit 0"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let pid = soltar(&mut cmd).expect("spawn sh");
        assert!(pid > 0, "a detached child has a pid");
        let tope = Instant::now() + Duration::from_secs(2);
        while vivo(pid) {
            assert!(
                Instant::now() < tope,
                "child {pid} still around after 2s: zombie"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    #[cfg(unix)]
    fn the_unix_shell_is_bin_sh() {
        assert_eq!(
            super::shell().expect("unix shell"),
            std::path::PathBuf::from("/bin/sh")
        );
    }

    /// Windows: the found shell runs `echo ok` (Git for Windows provides it
    /// on the CI runners; without one this test fails naming the install).
    #[test]
    #[cfg(windows)]
    fn the_windows_shell_runs_echo_ok() {
        let shell = super::shell().expect("a shell (install Git for Windows if missing)");
        let salida = Command::new(shell)
            .args(["-c", "echo ok"])
            .stdin(Stdio::null())
            .output()
            .expect("run echo ok through the shell");
        assert!(salida.status.success(), "echo ok failed: {salida:?}");
        assert_eq!(String::from_utf8_lossy(&salida.stdout).trim(), "ok");
    }

    #[test]
    fn nonpositive_pids_are_never_alive() {
        assert!(
            !viva(0),
            "pid 0 signals the caller's own group, not a process"
        );
        assert!(!viva(-1));
    }

    #[test]
    fn own_pid_is_alive() {
        let pid = i32::try_from(std::process::id()).expect("own pid fits i32");
        assert!(viva(pid));
        assert!(viva_u64(u64::try_from(pid).expect("pid fits u64")));
        assert!(viva_i64(i64::from(pid)));
    }

    #[test]
    #[cfg(unix)]
    fn pid_1_is_alive() {
        // launchd/init belongs to another user: EPERM still proves existence.
        assert!(viva(1));
    }

    #[test]
    #[cfg(unix)]
    fn a_pid_that_just_exited_is_dead() {
        let mut hijo = Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sh");
        let pid = i32::try_from(hijo.id()).expect("child pid fits i32");
        hijo.wait().expect("wait sh");
        assert!(!viva(pid), "pid {pid} just exited and was reaped");
    }

    #[test]
    fn out_of_range_widths_are_dead() {
        assert!(!viva_u64(u64::MAX));
        assert!(!viva_i64(i64::MIN));
    }

    #[test]
    fn reports_a_missing_binary() {
        let mut cmd = Command::new("/no/such/relay-fake-proceso");
        assert!(
            soltar(&mut cmd).is_err(),
            "a missing binary is an error, not a pid"
        );
    }

    /// The Windows tree: launch a parent with a grandchild, watch it alive,
    /// kill the whole tree, watch it gone. Only compiled on Windows (the
    /// macOS suite covers the unix walk above).
    #[test]
    #[cfg(windows)]
    fn arbol_windows_se_lanza_consulta_y_mata() {
        use super::terminar_arbol;
        // A parent `ping` plus a grandchild `cmd /c ping`: a bare child
        // kill would orphan the grandchild, the tree kill must not.
        let mut cmd = Command::new("cmd");
        cmd.args([
            "/C",
            "start /b cmd /c \"ping -n 120 127.0.0.1>nul\" & ping -n 120 127.0.0.1>nul",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
        let pid = soltar(&mut cmd).expect("spawn cmd tree");
        let raiz = i32::try_from(pid).expect("child pid fits i32");
        assert!(viva(raiz), "the launched tree reads alive");
        let _ = terminar_arbol(raiz);
        let tope = Instant::now() + Duration::from_secs(10);
        while viva(raiz) {
            assert!(
                Instant::now() < tope,
                "tree root {raiz} still alive 10s after the tree kill"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn campos_dueno_son_los_dos_conocidos() {
        assert_eq!(CAMPOS_DUENO, ["dueno", "drenador"]);
    }

    // ── Detener con prueba (DETENER-CON-PRUEBA) ──────────────────────────

    fn fila(pid: i32, inicio: u64) -> Fila {
        Fila {
            pid,
            ppid: 1,
            inicio,
            pgid: pid,
            zombi: false,
        }
    }

    fn limites_cortos() -> Limites {
        Limites {
            gracia: std::time::Duration::from_millis(20),
            paso: std::time::Duration::from_millis(1),
            limite: std::time::Duration::from_millis(20),
        }
    }

    /// A pid reused by a later process (another start time) never gets the
    /// hard kill, and reads as gone: the photographed process is.
    #[test]
    fn pid_reutilizado_con_otra_hora_de_inicio_no_recibe_sigkill() {
        let foto = fila(42, 100);
        let reutilizado = fila(42, 200);
        assert!(!misma_identidad(&foto, &reutilizado));
        let vueltas = std::cell::Cell::new(0);
        let tabla = || {
            vueltas.set(vueltas.get() + 1);
            Some(if vueltas.get() == 1 {
                vec![foto]
            } else {
                vec![reutilizado]
            })
        };
        let duras = std::cell::RefCell::new(Vec::new());
        let senal = |pid: i32, clase: Senal| {
            if clase == Senal::Dura {
                duras.borrow_mut().push(pid);
            }
        };
        let r = terminar_arbol_con(42, limites_cortos(), &tabla, &senal);
        assert_eq!(r, Detencion::Probada(Fuente::SalidaObservada));
        assert!(duras.borrow().is_empty(), "{:?}", duras.borrow());
    }

    /// A process that keeps its identity past the grace and the kill limit
    /// is `SinPrueba`, never a false success.
    #[test]
    fn un_proceso_que_no_muere_devuelve_sin_prueba() {
        let foto = fila(43, 100);
        let tabla = || Some(vec![foto]);
        let duras = std::cell::RefCell::new(Vec::new());
        let senal = |pid: i32, clase: Senal| {
            if clase == Senal::Dura {
                duras.borrow_mut().push(pid);
            }
        };
        let r = terminar_arbol_con(43, limites_cortos(), &tabla, &senal);
        assert!(duras.borrow().contains(&43), "{:?}", duras.borrow());
        let Detencion::SinPrueba(razon) = r else {
            panic!("se esperaba SinPrueba, llegó {r:?}");
        };
        assert!(razon.contains("43"), "{razon}");
    }

    /// A child that dies leaving a live grandchild is not proof: the
    /// grandchild stays tracked from the first snapshot even after it is
    /// reparented away from the root.
    #[test]
    fn un_nieto_vivo_tras_morir_el_hijo_no_da_prueba() {
        let raiz = Fila {
            pid: 60,
            ppid: 1,
            inicio: 100,
            pgid: 60,
            zombi: false,
        };
        let hijo = Fila {
            pid: 61,
            ppid: 60,
            inicio: 101,
            pgid: 60,
            zombi: false,
        };
        let nieto = Fila {
            pid: 62,
            ppid: 61,
            inicio: 102,
            pgid: 60,
            zombi: false,
        };
        let vueltas = std::cell::Cell::new(0);
        let tabla = || {
            vueltas.set(vueltas.get() + 1);
            Some(if vueltas.get() == 1 {
                vec![raiz, hijo, nieto]
            } else {
                vec![nieto]
            })
        };
        let r = terminar_arbol_con(60, limites_cortos(), &tabla, &|_, _| {});
        let Detencion::SinPrueba(razon) = r else {
            panic!("un nieto vivo no puede dar prueba, llegó {r:?}");
        };
        assert!(razon.contains("62"), "{razon}");
    }

    /// An unreadable table mid-sweep is doubt, not proof.
    #[test]
    fn una_tabla_ilegible_es_sin_prueba() {
        let foto = fila(44, 100);
        let vueltas = std::cell::Cell::new(0);
        let tabla = || {
            vueltas.set(vueltas.get() + 1);
            (vueltas.get() == 1).then(|| vec![foto])
        };
        let r = terminar_arbol_con(44, limites_cortos(), &tabla, &|_, _| {});
        assert!(!r.es_probada());
        assert!(r.razon().unwrap().contains("tabla"), "{r:?}");
    }

    /// A start time that cannot be read proves nothing: the stop treats it
    /// as another process, liveness keeps it.
    #[test]
    fn una_hora_de_inicio_ilegible_no_es_el_proceso_registrado() {
        assert_eq!(identidad(500, None, Some(100)), Identidad::Ilegible);
        assert_eq!(identidad(500, Some(0), Some(100)), Identidad::Ilegible);
        assert_eq!(identidad(500, Some(500), Some(100)), Identidad::Misma);
        assert_eq!(identidad(500, Some(501), Some(100)), Identidad::Otra);
        assert_eq!(identidad(0, Some(0), None), Identidad::Ilegible);
    }

    /// Nothing recorded before the machine booted survives it, whatever the
    /// pid reads now (the recycled-pid case after a reboot).
    #[test]
    fn un_proceso_registrado_antes_del_arranque_es_otro() {
        let arranque = 10_000;
        assert_eq!(identidad(1_000, None, Some(arranque)), Identidad::Otra);
        assert_eq!(
            identidad(1_000, Some(1_000), Some(arranque)),
            Identidad::Otra
        );
        // A clock correction moves the boot time by seconds, not minutes.
        let justo = arranque - DERIVA_ARRANQUE + 1;
        assert_eq!(
            identidad(justo, Some(justo), Some(arranque)),
            Identidad::Misma
        );
    }

    /// Nothing of the tree in the table is proof of absence, not a failure.
    #[test]
    fn un_arbol_ausente_es_prueba_de_ausencia() {
        let r = terminar_arbol_con(45, limites_cortos(), &|| Some(vec![]), &|_, _| {});
        assert_eq!(r, Detencion::Probada(Fuente::Ausente));
    }

    #[test]
    fn dueno_vivo_es_vivo() {
        let vivo = i64::from(std::process::id());
        let fila = serde_json::json!({"dueno": vivo});
        assert_eq!(duenos(&fila), Duenos::Vivo);
    }

    #[test]
    fn todos_los_duenos_muertos_son_muertos() {
        let fila = serde_json::json!({"dueno": 999_999_999, "drenador": 999_999_998});
        assert_eq!(duenos(&fila), Duenos::Muertos);
    }

    #[test]
    fn sin_dueno_ni_drenador_es_sin_pid() {
        for fila in [
            serde_json::json!({}),
            serde_json::json!({"estado": "corriendo"}),
            serde_json::json!({"dueno": "abc", "drenador": 1.5}),
        ] {
            assert_eq!(duenos(&fila), Duenos::SinPid, "{fila}");
        }
    }

    #[test]
    fn un_dueno_vivo_entre_muertos_es_vivo() {
        let vivo = i64::from(std::process::id());
        let fila = serde_json::json!({"dueno": 999_999_999, "drenador": vivo});
        assert_eq!(duenos(&fila), Duenos::Vivo);
    }

    #[test]
    fn listar_trae_el_proceso_propio() {
        let tabla = super::listar().expect("snapshot readable");
        let propio = std::process::id();
        let fila = tabla
            .iter()
            .find(|p| p.pid == propio)
            .expect("own pid in the snapshot");
        assert!(!fila.name.is_empty(), "own row carries a name: {fila:?}");
        assert!(fila.start_time > 0, "own row carries a start time");
        assert_eq!(
            super::pids_con_archivos_bajo(std::path::Path::new("/")),
            None
        );
    }

    /// A thread is not a process: the snapshot keeps one row for this test
    /// binary however many threads it runs.
    #[test]
    fn listar_no_cuenta_los_hilos_como_procesos() {
        let (soltar, espera) = std::sync::mpsc::channel::<()>();
        let hilo = std::thread::Builder::new()
            .name("relay-hilo".to_string())
            .spawn(move || espera.recv().is_ok())
            .expect("thread");
        let tabla = super::listar().expect("snapshot readable");
        soltar.send(()).expect("thread waits");
        assert!(hilo.join().expect("thread ends"));
        assert!(
            !tabla.iter().any(|p| p.name == "relay-hilo"),
            "a thread is listed as a process"
        );
    }

    /// The snapshot never opens the threads of a process: on Linux those
    /// were thousands of files per snapshot on a busy machine.
    #[test]
    fn listar_reads_the_texts_of_processes_but_not_of_their_threads() {
        let (soltar, espera) = std::sync::mpsc::channel::<()>();
        let hilo = std::thread::spawn(move || espera.recv().is_ok());
        let mut sistema = None;
        let tabla = super::fotografiar(&mut sistema, false).expect("snapshot readable");
        let propio = std::process::id();
        let fila = tabla.iter().find(|p| p.pid == propio).expect("own row");
        assert!(!fila.environ.is_empty(), "own environment is read");
        assert!(!fila.cmdline.is_empty(), "own argv is read");
        let con_hilos = sistema
            .iter()
            .flat_map(|s| s.processes().values())
            .filter(|p| p.tasks().is_some_and(|t| !t.is_empty()))
            .count();
        soltar.send(()).expect("thread waits");
        assert!(hilo.join().expect("thread ends"));
        assert_eq!(con_hilos, 0, "the snapshot walked the threads");
    }

    /// One process asked alone reads the same start time as the whole
    /// table: the recorded identity of a running dev must not change with
    /// the way it is read.
    #[test]
    fn a_single_process_reads_the_start_time_of_the_table() {
        let tabla = super::listar().expect("snapshot readable");
        let propio = std::process::id();
        let fila = tabla.iter().find(|p| p.pid == propio).expect("own row");
        assert_eq!(super::inicio(propio), Some(fila.start_time));
        assert_eq!(super::inicio_leido(999_999_999), Some(None));
    }

    #[test]
    fn ancestros_suben_hasta_la_raiz_y_cortan_ciclos() {
        use super::{ancestros, ProcesoInfo};
        let fila = |pid: u32, ppid: u32| ProcesoInfo {
            pid,
            ppid,
            name: String::new(),
            exe: std::path::PathBuf::new(),
            cmdline: Vec::new(),
            cwd: std::path::PathBuf::new(),
            environ: Vec::new(),
            cpu_percent: None,
            rss_bytes: 0,
            start_time: 0,
            zombie: false,
        };
        let tabla = vec![fila(10, 9), fila(9, 1), fila(3, 2)];
        assert_eq!(ancestros(&tabla, 10), vec![10, 9]);
        assert_eq!(ancestros(&tabla, 99), vec![99]);
        let ciclo = vec![fila(2, 3), fila(3, 2)];
        assert_eq!(ancestros(&ciclo, 2), vec![2, 3]);
    }

    #[test]
    fn campo_no_entero_se_ignora() {
        let vivo = i64::from(std::process::id());
        let fila = serde_json::json!({"dueno": "no-un-pid", "drenador": vivo});
        assert_eq!(duenos(&fila), Duenos::Vivo);
        let fila = serde_json::json!({"dueno": "no-un-pid"});
        assert_eq!(duenos(&fila), Duenos::SinPid);
    }
}
