//! Entorno y reloj como traits inyectables: nada de `std::env` ni reloj real
//! fuera de este modulo. Un solo doble comun en [`testkit`].

use crate::evento::Instante;

/// Reloj monotono del motor: descuenta el reposo, lo pone quien lo inyecta.
pub trait Reloj {
    /// Momento actual en RFC 3339.
    fn ahora(&self) -> Instante;
}

/// Entorno (variables, casa, sesion): se inyecta, no se hereda.
pub trait Entorno {
    /// Una variable del entorno del lanzador.
    fn var(&self, nombre: &str) -> Option<String>;
}

/// Entorno real del proceso. El unico punto con `std::env` del workspace.
pub struct Sistema;

impl Entorno for Sistema {
    fn var(&self, nombre: &str) -> Option<String> {
        if nombre == "HOME" {
            return casa().map(|c| c.to_string_lossy().into_owned());
        }
        std::env::var(nombre).ok()
    }
}

/// Non-interactive editor environment for agent sessions.
///
/// Every session the core spawns (dev, gate child) carries these pinned:
/// no `git` invocation under them can open an editor and hang the turn.
/// `GIT_EDITOR`/`GIT_SEQUENCE_EDITOR` cover git itself; `EDITOR`/`VISUAL`
/// cover tools git shells out to and any other program asking for an
/// editor. Values are `true` (exit 0, empty buffer), never a path.
pub const SESSION_NO_EDITOR: [(&str, &str); 4] = [
    ("GIT_EDITOR", "true"),
    ("GIT_SEQUENCE_EDITOR", "true"),
    ("EDITOR", "true"),
    ("VISUAL", "true"),
];

/// Pins [`SESSION_NO_EDITOR`] into `env`, overriding any inherited value.
///
/// An interactive editor inherited from the launcher would hang a headless
/// session on the first message-less `git commit` or `rebase --continue`,
/// so the pinned values always win over what is already there.
pub fn pin_no_editor(env: &mut Vec<(String, String)>) {
    env.retain(|(k, _)| !SESSION_NO_EDITOR.iter().any(|(p, _)| p == k));
    env.extend(
        SESSION_NO_EDITOR
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string())),
    );
}

/// Hermetic environment for every `git` the workspace spawns in production.
///
/// Prompts can never hang a headless session, replace refs stay off
/// (history must be what it is), and the server cannot upgrade the protocol
/// into an interactive credential dance. System and global config both
/// stay enabled on purpose: the credential helper usually lives in the
/// system file (`osxkeychain` in Apple's git, `manager` in Git for
/// Windows), so dropping it breaks every push of the motor and the PM
/// (`could not read Username`, 2026-12-15). Hermetic fixtures pin
/// `GIT_CONFIG_NOSYSTEM` themselves (`testkit::git`). Messages stay in
/// English whatever the language of the machine: callers read them («remote
/// ref does not exist»), and a translated one passes for another failure.
/// The single owner: every production `git` spawns through [`entorno_git`].
pub const GIT_ENV: [(&str, &str); 4] = [
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_NO_REPLACE_OBJECTS", "1"),
    ("GIT_PROTOCOL_FROM_USER", "0"),
    ("LC_ALL", "C"),
];

/// The single `git` constructor of the workspace: `git` with [`GIT_ENV`]
/// pinned plus an explicit `file`-transport allowlist. All production
/// `Command::new("git")` go through here (enforced by `primitivas_unicas`);
/// callers only add args, dirs and additive env.
///
/// `GIT_PROTOCOL_FROM_USER=0` treats remote URLs read from config (like an
/// `origin` pointing at a local path, the shape every fixture repo uses) as
/// not-from-user, and git then refuses the `file` transport for them
/// (`fatal: transport 'file' not allowed`). The explicit
/// `-c protocol.file.allow=always` restores exactly that transport while
/// keeping the guard for every other protocol: `file` cannot upgrade into a
/// credential dance, and command-line `-c` wins over repo config.
#[must_use]
pub fn entorno_git() -> std::process::Command {
    // On Windows the resolved path, so a `git.cmd` first on PATH (a
    // wrapper or a test double) wins over a later `git.exe`:
    // `Command::new("git")` alone never finds the batch spelling.
    #[cfg(windows)]
    let programa =
        crate::fs::resolve_program("git").unwrap_or_else(|| std::path::PathBuf::from("git"));
    #[cfg(not(windows))]
    let programa = std::path::PathBuf::from("git");
    let mut cmd = std::process::Command::new(programa);
    cmd.envs(GIT_ENV);
    cmd.args(["-c", "protocol.file.allow=always"]);
    cmd
}

/// Test-suite marker: a process running under the test suite (the nextest
/// setup script exports it, tests pin it per command). Under the suite
/// relay launches nothing detached and skips real waits on outside services.
pub const SUITE: &str = "AGENT_RELAY_TEST_REPO";

/// Whether this process runs under the test suite ([`SUITE`] set and not
/// blank). The single reading every "nothing real under the suite" branch
/// shares.
#[must_use]
pub fn en_suite() -> bool {
    std::env::var(SUITE).is_ok_and(|v| !v.trim().is_empty())
}

/// Heavy-slot hold marker: set for the children of a slot holder, so a heavy
/// command under it (cargo test running cargo build) runs straight through
/// instead of waiting for a second slot. The skill build sets it too: it
/// never queues for a slot (SKILL-SIN-RANURA).
pub const SLOT_HELD: &str = "RELAY_SLOT_HELD";

/// Head a skill build compiles (`firma::compile_in` sets it for the build's
/// children). At runtime it marks a descendant of a skill publish: such a
/// process (the cargo slot shim, a build script) never runs the skill
/// freshness gate, which would publish again and wait forever on the build
/// lock its own ancestor holds (PUERTA-DENTRO-DE-BUILD).
pub const BUILD_HEAD: &str = "RELAY_BUILD_HEAD";

/// Program that compiles the skill binary (`relay-dist`'s `firma` publish):
/// unset or blank runs `cargo` from `PATH` (production); tests point it at a
/// fake `cargo` double, so no test launches a real `cargo build`.
pub const CARGO: &str = "RELAY_CARGO";

/// Heavy-slot gate marker: the gate runner sets [`SLOT_GATE`] in the
/// environment its phases inherit, so a heavy command shim
/// (`relay recursos slot`) knows its caller is a gate and the slot queue
/// serves it before any waiting dev command. Any non-empty value counts.
pub const SLOT_GATE: &str = "RELAY_SLOT_GATE";

/// Prefix of the line a heavy-slot taker prints on stderr after waiting
/// (`relay recursos slot`): `relay: ranura pesada tras esperar <s> s`.
/// The gate log carries it, and the gate sums every such line into its
/// row, so the panel and the metrics show the gate time lost to slots.
pub const SLOT_WAIT_PREFIX: &str = "relay: ranura pesada tras esperar ";

/// The user's home: `HOME`, then `USERPROFILE`, then
/// `HOMEDRIVE`/`HOMEPATH` (the Windows spellings of the same place),
/// else the account's home directory from the system user database.
/// No `cfg`: every platform reads the same variables in the same order,
/// so `~` and `$HOME` resolve to the same directory on Windows and Unix.
///
/// A process started by launchd or another supervisor may run without
/// any of them; joining onto an empty one silently yields a path
/// relative to the working directory (the native launcher then found no
/// harness adapter and blocked every launch). `None` only when no source
/// knows the user.
#[must_use]
pub fn casa() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .filter(|h| !h.is_empty())
                .map(std::path::PathBuf::from)
        })
        .or_else(|| {
            let drive = std::env::var_os("HOMEDRIVE");
            let path = std::env::var_os("HOMEPATH");
            match (drive, path) {
                (Some(drive), Some(path)) if !drive.is_empty() && !path.is_empty() => {
                    let mut home = drive;
                    home.push(path);
                    Some(std::path::PathBuf::from(home))
                }
                _ => None,
            }
        })
        .or_else(std::env::home_dir)
        .filter(|h| !h.as_os_str().is_empty())
}

/// Canonical name of the machine house (`~/.agent-relay`): the single
/// precedence point for the house is [`CASAS_ENV`].
pub const CASA_ENV: &str = "AGENT_RELAY_CASA";

/// Legacy alias of the machine house: house-only, **never** a gestion
/// (the gestion is `AGENT_RELAY_GESTION`/`GESTION`, see `gestion_declarada`
/// in `relay-config`). Kept so the installed motor service and the testkit,
/// which pin `AGENT_RELAY_DIR`, keep working unchanged.
pub const DIR_LEGACY_ENV: &str = "AGENT_RELAY_DIR";

/// House variables in precedence order: canonical `AGENT_RELAY_CASA` wins
/// over the legacy alias `AGENT_RELAY_DIR`; blank values never win.
const CASAS_ENV: [&str; 2] = [CASA_ENV, DIR_LEGACY_ENV];

fn no_blanca(valor: &str) -> bool {
    !valor.trim().is_empty()
}

/// The machine house named by an injected environment: [`CASA_ENV`] when
/// set and non-blank, else the legacy alias [`DIR_LEGACY_ENV`]. `None`
/// when neither names a house (the caller falls back to `~/.agent-relay`).
#[must_use]
pub fn casa_de_entorno(sistema: &impl Entorno) -> Option<std::path::PathBuf> {
    CASAS_ENV
        .iter()
        .find_map(|nombre| sistema.var(nombre).filter(|v| no_blanca(v)))
        .map(std::path::PathBuf::from)
}

/// The machine registry dir: `AGENT_RELAY_CASA` when set and non-blank,
/// else the legacy alias `AGENT_RELAY_DIR`, else `~/.agent-relay` under
/// [`casa`]. The single definition every caller that used to copy this
/// resolution now shares (CONS-PRIMITIVAS); the legacy name is house-only
/// and never resolves a gestion.
#[must_use]
pub fn agent_relay_dir() -> Option<std::path::PathBuf> {
    for nombre in CASAS_ENV {
        if let Some(dir) = std::env::var_os(nombre) {
            if !dir.to_string_lossy().trim().is_empty() {
                return Some(std::path::PathBuf::from(dir));
            }
        }
    }
    casa()
        .filter(|h| !h.to_string_lossy().trim().is_empty())
        .map(|h| h.join(".agent-relay"))
}

/// The path of the running binary, as the operating system reports it,
/// made live again when an install replaced the file underneath a
/// running process: on Linux `current_exe()` then ends in
/// ` (deleted)` and names a path that no longer exists, so every child
/// spawned with it failed with `No such file or directory`. The single
/// `current_exe` owner: production code that needs its own binary goes
/// through here, never through `std::env::current_exe()` directly.
#[must_use]
pub fn exe_actual() -> Option<std::path::PathBuf> {
    std::env::current_exe().ok().map(|exe| live_exe_path(&exe))
}

/// The live path for a path the operating system reported for the
/// running binary: unchanged when it exists (a binary whose real name
/// ends in ` (deleted)` included); when it does not exist and ends in
/// ` (deleted)` but the suffix-free path is a file, that path — the
/// binary an install left there after replacing the running one.
#[must_use]
pub fn live_exe_path(reported: &std::path::Path) -> std::path::PathBuf {
    if reported.exists() {
        return reported.to_path_buf();
    }
    let Some(text) = reported.to_str() else {
        return reported.to_path_buf();
    };
    let Some(base) = text.strip_suffix(" (deleted)") else {
        return reported.to_path_buf();
    };
    let candidate = std::path::PathBuf::from(base);
    if candidate.is_file() {
        candidate
    } else {
        reported.to_path_buf()
    }
}

/// The real executable path: [`exe_actual`] canonicalized, so a binary
/// invoked through a symlink resolves to the file it lives in (on macOS
/// `current_exe()` returns the symlink path itself, which made every
/// ancestor walk from it miss the checkout root). `None` when the path
/// cannot be known or canonicalized. Callers that deduce routes from
/// the binary start here.
#[must_use]
pub fn exe_real() -> Option<std::path::PathBuf> {
    exe_actual().and_then(|exe| crate::fs::canonical(&exe).ok())
}

/// Current epoch seconds (the wall clock as `f64`, `0.0` when the system
/// clock is unavailable). The free-standing epoch clock every crate used to
/// copy; the typed clock is [`Reloj::ahora`].
#[must_use]
pub fn epoch_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// [`epoch_now`] as whole seconds, truncated (the `now_secs`/`ahora_epoch`
/// u64 shape several crates used to copy).
#[must_use]
pub fn epoch_now_secs() -> u64 {
    epoch_now() as u64
}

/// [`epoch_now`] in milliseconds, exact (the `ahora_ms` i64 shape).
#[must_use]
pub fn epoch_now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

/// [`epoch_now`] with the `RELAY_AHORA_EPOCH` test override (a fixed epoch
/// from the launcher environment wins over the wall clock): the variant the
/// `pendientes` CLI edge reads.
#[must_use]
pub fn epoch_now_fijo() -> f64 {
    if let Some(fijo) = Sistema.var("RELAY_AHORA_EPOCH") {
        if let Ok(e) = fijo.trim().parse::<f64>() {
            return e;
        }
    }
    epoch_now()
}

/// Current instant as its RFC 3339 text (`Sistema.ahora()`), for callers
/// that stamp text records rather than [`Instante`] values.
#[must_use]
pub fn now_stamp() -> String {
    Sistema.ahora().as_str().to_string()
}

/// Current local civil stamp (`YYYY-MM-DDTHH:MM:SS±HH:MM`) of the machine's
/// clock, for display fields (queue bookkeeping, log lines, local day
/// windows). The local timezone is a presentation concern; anything stored
/// as an event `ts` goes through `relay_core::tiempo::utc` instead.
///
/// Computed in-process: the epoch plus the offset in force at that very
/// instant (see [`local_offset_at`]), formatted by
/// `tiempo::instante_local_de`. No child process is launched, and nothing
/// is cached, so a DST transition (or a zone change applied while this
/// process is already running) is reflected on the next call.
#[must_use]
pub fn stamp_local() -> String {
    let epoch = epoch_now() as i64;
    crate::tiempo::instante_local_de(epoch, local_offset_at(epoch))
}

/// UTC offset in seconds in force in the machine's local timezone at the
/// given epoch instant (`0` when the OS cannot answer). Asked of the OS
/// on every call and never cached in this process: the offset is a
/// function of the instant (DST rules included) and of the zone
/// configuration, both of which can change under a long-running process.
#[must_use]
pub fn local_offset_at(epoch_secs: i64) -> i64 {
    #[cfg(unix)]
    {
        local_offset_at_unix(epoch_secs)
    }
    #[cfg(windows)]
    {
        local_offset_at_windows(epoch_secs)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = epoch_secs;
        0
    }
}

/// Unix: `localtime_r` applies the zone rules in force at that instant,
/// so both sides of a DST change answer with their own `tm_gmtoff`.
/// POSIX does not require it to re-read the zone configuration (glibc
/// reads it only on first use), so `tzset()` is called first: a zone
/// change applied while this process is already running (a `TZ` change
/// or a system zone switch) is then picked up on the next call.
#[cfg(unix)]
#[allow(unsafe_code)]
fn local_offset_at_unix(epoch_secs: i64) -> i64 {
    // The `libc` crate does not declare `tzset` on Unix; the symbol is
    // provided by the system C library every Unix target links.
    extern "C" {
        fn tzset();
    }
    // SAFETY: `tzset` takes no arguments and only refreshes the C
    // library's timezone state from the environment/filesystem.
    unsafe {
        tzset();
    }
    let instante = epoch_secs as libc::time_t;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: `localtime_r` writes one `tm` into the pointed-to buffer and
    // returns null without initializing it on failure; the buffer is only
    // read when the returned pointer is non-null.
    let result = unsafe { libc::localtime_r(&instante, tm.as_mut_ptr()) };
    if result.is_null() {
        0
    } else {
        // SAFETY: a non-null result means `tm` was fully initialized.
        unsafe { tm.assume_init() }.tm_gmtoff
    }
}

/// Windows: converting the instant with `SystemTimeToTzSpecificLocalTime`
/// (null zone info = the system's current zone) applies the DST rules in
/// force at that instant; the offset is the local reading minus UTC.
#[cfg(windows)]
#[allow(unsafe_code)]
fn local_offset_at_windows(epoch_secs: i64) -> i64 {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::Time::SystemTimeToTzSpecificLocalTime;

    let (anyo, mes, dia) = crate::tiempo::civil_desde_dias(epoch_secs.div_euclid(86_400));
    let resto = epoch_secs.rem_euclid(86_400);
    let utc = SYSTEMTIME {
        wYear: anyo as u16,
        wMonth: mes as u16,
        wDayOfWeek: 0,
        wDay: dia as u16,
        wHour: (resto / 3_600) as u16,
        wMinute: (resto % 3_600 / 60) as u16,
        wSecond: (resto % 60) as u16,
        wMilliseconds: 0,
    };
    let mut local = SYSTEMTIME {
        wYear: 0,
        wMonth: 0,
        wDayOfWeek: 0,
        wDay: 0,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };
    // SAFETY: `utc` is a valid `SYSTEMTIME`, `local` is a valid out-buffer,
    // and the conversion is documented thread-safe.
    let ok = unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) };
    if ok == 0 {
        return 0;
    }
    let local_secs = dias_desde_civil(local.wYear as i64, local.wMonth as i64, local.wDay as i64)
        * 86_400
        + (local.wHour as i64) * 3_600
        + (local.wMinute as i64) * 60
        + local.wSecond as i64;
    local_secs - epoch_secs
}

/// Days from the civil epoch (1970-01-01) to a civil date (Hinnant's
/// algorithm): the single date primitive replacing the per-crate copies.
#[must_use]
pub fn dias_desde_civil(anyo: i64, mes: i64, dia: i64) -> i64 {
    let y = if mes <= 2 { anyo - 1 } else { anyo };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mes + 9) % 12;
    let doy = (153 * mp + 2) / 5 + dia - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

impl Reloj for Sistema {
    fn ahora(&self) -> Instante {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let (anyo_i, mes, dia) = crate::tiempo::civil_desde_dias((secs / 86_400) as i64);
        let anyo = anyo_i as u32;
        let resto = (secs % 86_400) as u32;
        // Válido por construcción (ASCII de 20 caracteres con `T`): la reserva
        // solo existe porque el reloj no puede fallar (M-79, sin `expect`).
        Instante::nuevo(format!(
            "{anyo:04}-{mes:02}-{dia:02}T{:02}:{:02}:{:02}Z",
            resto / 3_600,
            resto % 3_600 / 60,
            resto % 60,
        ))
        .unwrap_or_else(|_| Instante::epoca())
    }
}

/// A supervised child process: a live handle with an owner, never a bare pid.
///
/// The engine spawns every dev session as a child in its own process group;
/// dropping or stopping it kills the whole group. Pid files on disk only
/// serve to adopt sessions on restart.
/// Unit tests use [`testkit::FakeProcess`]: a scheduled fake `sleep` with
/// no process behind it, driven by the fake clock.
pub trait Proceso {
    /// Operating-system pid, for pid-file adoption only.
    fn pid(&self) -> u32;
    /// Still running. A zombie counts as finished: the owner reaps it.
    fn viva(&self) -> bool;
    /// Kills the whole process group; a noop when already finished.
    fn matar(&mut self);
    /// Advances the liveness clock of the handle; the live child ignores it,
    /// the double moves its fake `sleep` forward. The engine tick calls it.
    fn fijar_ahora(&mut self, _ahora: f64) {}
}

/// Spawns supervised children. The live engine wires `tokio::process` here
/// (RUST-54/55); the quota and adoption already run on this trait.
pub trait Criador {
    /// The child handle this spawner owns.
    type Hijo: Proceso;
    /// Spawns `programa` as a supervised child of the engine.
    fn lanzar(&mut self, programa: &str, args: &[&str]) -> Result<Self::Hijo, String>;
}

/// The forge seam: every `gh` call of `registrar-pr`, `open_pr` and the
/// engine rule goes through here (RUST-62). Production shells out to the
/// `gh` CLI (`relay-git::GhCli`); tests use [`testkit::FakeGitHub`].
/// No `std::env`, no `std::process` here: the seam only moves strings.
pub trait GitHub {
    /// `owner/name` of the `origin` remote of `repo`.
    fn repo_visto(&self, repo: &str) -> Result<String, String>;
    /// `owner/name` the forge itself reports (`gh repo view`).
    fn nombre_forja(&self, repo: &str) -> Result<String, String>;
    /// Raw body of `gh api <ruta>` on `repo`.
    fn api(&self, repo: &str, ruta: &str) -> Result<String, String>;
    /// Raw body of `gh pr view <number> --json state,mergeCommit` on
    /// `repo`: `state` (`MERGED` closes a merge row) and `mergeCommit`
    /// (the merge commit the forge recorded, if any), unparsed.
    fn pr_view(&self, repo: &str, number: u64) -> Result<String, String>;
    /// Every page of a listing route as one JSON array of pages
    /// (`gh api --paginate --slurp <ruta>`). The default asks `api` for the
    /// same route, so a double stores the already-slurped body.
    fn api_paginada(&self, repo: &str, ruta: &str) -> Result<String, String> {
        self.api(repo, ruta)
    }
    /// Opens a PR (`base` <- `head`); returns its number.
    fn crear_pr(
        &mut self,
        repo: &str,
        base: &str,
        head: &str,
        titulo: &str,
        cuerpo: &str,
    ) -> Result<u64, String>;
    /// Closes a PR with a comment.
    fn cerrar_pr(&mut self, repo: &str, numero: u64, comentario: &str) -> Result<(), String>;
    /// Comments on a PR.
    fn comentar(&self, repo: &str, numero: u64, texto: &str) -> Result<(), String>;
}

/// Doble comun para tests: vive en [`crate::testkit`]; esta ruta se conserva
/// para los usos existentes (`relay_core::entorno::testkit`).
pub use crate::testkit;

#[cfg(test)]
mod tests {
    use super::{
        casa_de_entorno, dias_desde_civil, entorno_git, epoch_now, exe_actual, live_exe_path,
        local_offset_at, pin_no_editor, stamp_local, Entorno, CASA_ENV, DIR_LEGACY_ENV, GIT_ENV,
        SESSION_NO_EDITOR,
    };
    use std::collections::HashMap;

    struct EnvDePrueba(HashMap<String, String>);

    impl Entorno for EnvDePrueba {
        fn var(&self, nombre: &str) -> Option<String> {
            self.0.get(nombre).cloned()
        }
    }

    fn env_con(pares: &[(&str, &str)]) -> EnvDePrueba {
        EnvDePrueba(
            pares
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
        )
    }

    /// PUE-5: `AGENT_RELAY_CASA` is the canonical house and wins over the
    /// legacy alias `AGENT_RELAY_DIR`; with only the legacy name the house
    /// resolves exactly as before (the ~122 test pins stay valid).
    #[test]
    fn casa_canonica_manda_sobre_el_alias_legacy() {
        let solo_canonica = env_con(&[(CASA_ENV, "/tmp/casa-nueva")]);
        assert_eq!(
            casa_de_entorno(&solo_canonica),
            Some(std::path::PathBuf::from("/tmp/casa-nueva"))
        );
        let ambas = env_con(&[
            (CASA_ENV, "/tmp/casa-nueva"),
            (DIR_LEGACY_ENV, "/tmp/casa-vieja"),
        ]);
        assert_eq!(
            casa_de_entorno(&ambas),
            Some(std::path::PathBuf::from("/tmp/casa-nueva")),
            "con ambas variables manda la canónica"
        );
        let solo_legacy = env_con(&[(DIR_LEGACY_ENV, "/tmp/casa-vieja")]);
        assert_eq!(
            casa_de_entorno(&solo_legacy),
            Some(std::path::PathBuf::from("/tmp/casa-vieja")),
            "con solo el alias legacy la casa es la de siempre"
        );
        let canonica_en_blanco = env_con(&[(CASA_ENV, "  "), (DIR_LEGACY_ENV, "/tmp/casa-vieja")]);
        assert_eq!(
            casa_de_entorno(&canonica_en_blanco),
            Some(std::path::PathBuf::from("/tmp/casa-vieja")),
            "una canónica en blanco no tapa al alias"
        );
        assert_eq!(casa_de_entorno(&env_con(&[])), None);
    }

    #[test]
    fn pinning_adds_the_four_editor_vars() {
        let mut env = vec![("PATH".to_string(), "/bin".to_string())];
        pin_no_editor(&mut env);
        let map: HashMap<&str, &str> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(map["PATH"], "/bin");
        for (k, v) in SESSION_NO_EDITOR {
            assert_eq!(map[k], v, "session pins {k}={v}");
        }
    }

    #[test]
    fn pinning_overrides_an_inherited_interactive_editor() {
        let mut env = vec![
            ("GIT_EDITOR".to_string(), "vi".to_string()),
            ("EDITOR".to_string(), "nano".to_string()),
        ];
        pin_no_editor(&mut env);
        let map: HashMap<&str, &str> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(map["GIT_EDITOR"], "true");
        assert_eq!(map["EDITOR"], "true");
        assert_eq!(
            env.iter().filter(|(k, _)| k == "GIT_EDITOR").count(),
            1,
            "no duplicate entries"
        );
    }

    #[test]
    fn git_env_pins_the_hermetic_vars_and_keeps_the_credential_config() {
        let map: HashMap<&str, &str> = GIT_ENV.iter().copied().collect();
        assert_eq!(map.len(), 4, "one entry per var, no duplicates");
        assert!(
            !map.contains_key("GIT_CONFIG_NOSYSTEM"),
            "the system config holds the credential helper: dropping it breaks the push"
        );
        assert_eq!(map["GIT_TERMINAL_PROMPT"], "0");
        assert_eq!(map["GIT_NO_REPLACE_OBJECTS"], "1");
        assert_eq!(map["GIT_PROTOCOL_FROM_USER"], "0");
        assert!(
            !map.contains_key("GIT_CONFIG_GLOBAL"),
            "user identity and credential helpers stay enabled for the PM push"
        );
    }

    #[test]
    fn stamp_local_is_a_parseable_current_local_instant() {
        let before = epoch_now();
        let stamp = stamp_local();
        let after = epoch_now();
        assert_eq!(
            stamp.len(),
            25,
            "stamp shape YYYY-MM-DDTHH:MM:SS±HH:MM, got {stamp:?}"
        );
        let sign = stamp.as_bytes().get(19);
        assert!(
            matches!(sign, Some(b'+') | Some(b'-')),
            "offset sign at byte 19, got {stamp:?}"
        );
        assert_eq!(
            stamp.as_bytes().get(22),
            Some(&b':'),
            "offset colon at byte 22, got {stamp:?}"
        );
        let parsed = crate::tiempo::parsear_iso(&stamp);
        assert!(
            parsed.is_some_and(|t| t >= before - 1.0 && t <= after + 1.0),
            "stamp {stamp:?} must parse back to the current instant [{before}, {after}], got {parsed:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn local_offset_at_follows_the_zone_rules_around_dst_changes() {
        // `TZ` is process-global: serialize this test against itself.
        static TZ_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = match TZ_LOCK.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        let previous_tz = std::env::var_os("TZ");

        // Epoch of a civil UTC date-time, built from the civil primitive.
        let epoch = |y: i64, m: i64, d: i64, secs: i64| dias_desde_civil(y, m, d) * 86_400 + secs;
        let winter = epoch(2026, 1, 15, 12 * 3_600);
        let summer = epoch(2026, 7, 15, 12 * 3_600);
        let before_spring = epoch(2026, 3, 8, 6 * 3_600 + 59 * 60 + 59);
        let after_spring = epoch(2026, 3, 8, 7 * 3_600);
        let before_fall = epoch(2026, 11, 1, 5 * 3_600 + 59 * 60 + 59);
        let after_fall = epoch(2026, 11, 1, 6 * 3_600);

        std::env::set_var("TZ", "America/New_York");
        assert_eq!(
            local_offset_at(winter),
            -5 * 3_600,
            "standard time in January"
        );
        assert_eq!(local_offset_at(summer), -4 * 3_600, "daylight time in July");
        assert_eq!(
            local_offset_at(before_spring),
            -5 * 3_600,
            "just before spring forward"
        );
        assert_eq!(
            local_offset_at(after_spring),
            -4 * 3_600,
            "just after spring forward"
        );
        assert_eq!(
            local_offset_at(before_fall),
            -4 * 3_600,
            "just before fall back"
        );
        assert_eq!(
            local_offset_at(after_fall),
            -5 * 3_600,
            "just after fall back"
        );
        assert_eq!(
            crate::tiempo::instante_local_de(summer, local_offset_at(summer)),
            "2026-07-15T08:00:00-04:00"
        );
        assert_eq!(
            crate::tiempo::instante_local_de(winter, local_offset_at(winter)),
            "2026-01-15T07:00:00-05:00"
        );

        // The zone itself changes under the already-running process: the
        // next calls answer with the new zone, no restart involved.
        std::env::set_var("TZ", "Europe/Madrid");
        assert_eq!(
            local_offset_at(winter),
            3_600,
            "Madrid standard time in January"
        );
        assert_eq!(
            local_offset_at(summer),
            2 * 3_600,
            "Madrid daylight time in July"
        );

        match previous_tz {
            Some(value) => std::env::set_var("TZ", value),
            None => std::env::remove_var("TZ"),
        }
    }

    /// A language declared by the machine never reaches the messages of git:
    /// the pinned locale wins over an inherited `LC_ALL`/`LANGUAGE`.
    #[test]
    fn git_answers_in_english_on_a_machine_in_another_language() {
        let salida = entorno_git()
            .env("LANG", "es_ES.UTF-8")
            .env("LANGUAGE", "es_ES:es")
            .args(["rev-parse", "--verify", "no-such-ref-here"])
            .output()
            .expect("git runs");
        let texto = String::from_utf8_lossy(&salida.stderr).into_owned();
        assert!(
            texto.starts_with("fatal: Needed a single revision"),
            "{texto}"
        );
    }

    #[test]
    fn entorno_git_allows_the_file_transport() {
        let args: Vec<String> = entorno_git()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(
            args.windows(2)
                .any(|w| w[0] == "-c" && w[1] == "protocol.file.allow=always"),
            "every git spawn carries the file allowlist, got {args:?}"
        );
    }

    fn exe_test_dir(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("relay-live-exe-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create exe test dir");
        dir
    }

    #[test]
    fn deleted_suffix_is_stripped_when_the_base_is_a_file() {
        let dir = exe_test_dir("stripped");
        let base = dir.join("relay");
        std::fs::write(&base, b"bin").expect("write base binary");
        let reported = dir.join("relay (deleted)");
        assert!(!reported.exists());
        assert_eq!(live_exe_path(&reported), base);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleted_suffix_is_kept_when_the_reported_path_itself_exists() {
        let dir = exe_test_dir("kept");
        let reported = dir.join("relay (deleted)");
        std::fs::write(&reported, b"bin").expect("write deleted-named binary");
        assert_eq!(live_exe_path(&reported), reported);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleted_suffix_is_kept_when_the_base_is_not_a_file() {
        let dir = exe_test_dir("missing-base");
        let reported = dir.join("relay (deleted)");
        assert_eq!(live_exe_path(&reported), reported);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ordinary_reported_path_is_returned_unchanged() {
        let dir = exe_test_dir("ordinary");
        let reported = dir.join("relay");
        std::fs::write(&reported, b"bin").expect("write binary");
        assert_eq!(live_exe_path(&reported), reported);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn exe_actual_names_a_live_file_for_this_process() {
        let exe = exe_actual().expect("this process knows its binary");
        assert!(
            exe.is_file(),
            "exe_actual must name a live file, got {}",
            exe.display()
        );
        assert!(
            !exe.to_string_lossy().ends_with(" (deleted)"),
            "exe_actual must not keep the deleted suffix, got {}",
            exe.display()
        );
    }
}
