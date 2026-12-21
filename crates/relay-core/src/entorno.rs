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
/// `GIT_CONFIG_NOSYSTEM` themselves (`testkit::git`).
/// The single owner: every production `git` spawns through [`entorno_git`].
pub const GIT_ENV: [(&str, &str); 3] = [
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_NO_REPLACE_OBJECTS", "1"),
    ("GIT_PROTOCOL_FROM_USER", "0"),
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
    let mut cmd = std::process::Command::new("git");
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

/// The machine registry dir: `AGENT_RELAY_DIR` when set and non-blank, else
/// `~/.agent-relay` under [`casa`]. The single definition every caller that
/// used to copy this resolution now shares (CONS-PRIMITIVAS).
#[must_use]
pub fn agent_relay_dir() -> Option<std::path::PathBuf> {
    if let Some(dir) = std::env::var_os("AGENT_RELAY_DIR") {
        if !dir.to_string_lossy().trim().is_empty() {
            return Some(std::path::PathBuf::from(dir));
        }
    }
    casa()
        .filter(|h| !h.to_string_lossy().trim().is_empty())
        .map(|h| h.join(".agent-relay"))
}

/// The real executable path: `current_exe()` canonicalized, so a binary
/// invoked through a symlink resolves to the file it lives in (on macOS
/// `current_exe()` returns the symlink path itself, which made every
/// ancestor walk from it miss the checkout root). `None` when the path
/// cannot be known or canonicalized. The single `current_exe` owner:
/// callers that deduce routes from the binary start here.
#[must_use]
pub fn exe_real() -> Option<std::path::PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| std::fs::canonicalize(exe).ok())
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

/// [`epoch_now`] keeping the clock-failure case distinct (`None` before the
/// epoch instead of the `0.0` collapse): the demand-memo freshness variant.
#[must_use]
pub fn epoch_now_opcional() -> Option<f64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs_f64())
}

/// [`epoch_now`] with the `RELAY_AHORA_EPOCH` test override (a fixed epoch
/// from the launcher environment wins over the wall clock): the variant the
/// archivar/pendientes CLI edges shared as a copied `ahora_epoch` fn.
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
#[must_use]
pub fn stamp_local() -> String {
    // `date` prints `+HHMM`; stamps use `+HH:MM`.
    std::process::Command::new("date")
        .arg("+%Y-%m-%dT%H:%M:%S%z")
        .output()
        .ok()
        .map(|o| {
            let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if t.len() > 5 {
                let (a, b) = t.split_at(t.len() - 2);
                format!("{a}:{b}")
            } else {
                t
            }
        })
        .unwrap_or_default()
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

/// [`dias_desde_civil`] with the month/day range check the launch path
/// applies before trusting a parsed date (`None` outside `1..=12`/`1..=31`).
#[must_use]
pub fn dias_desde_civil_checked(anyo: i64, mes: i64, dia: i64) -> Option<i64> {
    if !(1..=12).contains(&mes) || !(1..=31).contains(&dia) {
        return None;
    }
    Some(dias_desde_civil(anyo, mes, dia))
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
    use super::{entorno_git, pin_no_editor, GIT_ENV, SESSION_NO_EDITOR};
    use std::collections::HashMap;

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
        assert_eq!(map.len(), 3, "one entry per var, no duplicates");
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
}
