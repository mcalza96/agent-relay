//! Bounded resources for launched devs (DEV-RECURSOS-ACOTADOS): every dev
//! the launcher starts runs at low priority with a capped thread count, on
//! any language and any project. The gate keeps its own config and its
//! normal priority; only dev children go through here.
//!
//! Two limits, one home:
//!
//! - Low priority: [`DEV_NICENESS`] (10) on Unix, applied by the child
//!   itself before it execs the command ([`low_priority_argv`]) so even its
//!   earliest forks inherit it, and verified after the spawn
//!   ([`lower_child_priority`]); [`BELOW_NORMAL_CLASS`] (the Windows
//!   priority class) baked into the spawn on Windows. Fail-open: when
//!   lowering is impossible the dev still launches and the caller logs the
//!   note from [`lower_child_priority`].
//! - Thread cap: [`threads_for`] (cores over the machine dev quota,
//!   floored at [`MIN_THREADS`]) rendered as [`thread_env`].
//!
//! Detaching the child into its own process group lives in the single owner
//! ([`crate::proceso::detach`]), so a group kill of the launcher never
//! reaches the dev.

#![forbid(unsafe_code)]

/// Niceness of a launched dev on Unix: low enough to yield to gates and
/// interactive work, high enough to still finish. Children inherit it.
pub const DEV_NICENESS: i32 = 10;

/// Floor of the thread cap: even a box with fewer cores than dev slots
/// still runs each dev with two threads.
pub const MIN_THREADS: usize = 2;

/// Thread cap for one dev: machine cores over the machine dev quota (the
/// existing per-machine quota), floored at [`MIN_THREADS`].
///
/// 10 cores over 3 devs gives 3; 2 cores over 3 devs gives 0, floored to 2.
#[must_use]
pub fn threads_for(cores: usize, dev_quota: usize) -> usize {
    cores
        .checked_div(dev_quota.max(1))
        .unwrap_or(0)
        .max(MIN_THREADS)
}

/// Logical cores of this machine, for [`threads_for`]; 4 when unreadable
/// (fail-open: a guess here only sizes a cap, it never refuses a launch).
#[must_use]
pub fn machine_cores() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get())
}

/// Thread cap for one dev on this machine under `dev_quota` dev slots.
#[must_use]
pub fn dev_threads(dev_quota: usize) -> usize {
    threads_for(machine_cores(), dev_quota)
}

/// Thread-cap environment of a dev child at `threads`: the five capped
/// variables every dev runs with (`MAKEFLAGS` carries the `-j` form `make`
/// reads). Declared project values win per variable at the merge site, so
/// this only fills the gaps.
#[must_use]
pub fn thread_env(threads: usize) -> Vec<(String, String)> {
    let n = threads.to_string();
    vec![
        ("RAYON_NUM_THREADS".to_string(), n.clone()),
        ("CARGO_BUILD_JOBS".to_string(), n.clone()),
        ("OMP_NUM_THREADS".to_string(), n.clone()),
        ("MAKEFLAGS".to_string(), format!("-j{n}")),
        ("UV_THREADPOOL_SIZE".to_string(), n),
    ]
}

/// Bakes low priority into the spawn on platforms that set it there
/// (Windows: below-normal class plus the own group, via `crate::fs`); a
/// no-op where the priority is applied to the child after the fork instead
/// (Unix: [`lower_child_priority`]).
pub fn apply_spawn_low_priority(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        crate::fs::apply_dev_spawn_flags(cmd);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

/// Low-priority argv for spawning `cmd` on Unix: a `sh` wrapper that
/// renices itself to [`DEV_NICENESS`] and then execs the command, so the
/// final process keeps its own `argv[0]` (the session watchers match on it)
/// and even its earliest forks inherit the niceness — a post-spawn renice
/// alone loses the race against a child that forks in the first
/// microseconds. No shell quoting of `cmd`: it travels as separate argv
/// entries behind `"$@"`, and `exec` keeps the pid the launcher tracks.
/// A missing `renice` fails open inside the wrapper (the `exec` still runs)
/// and [`lower_child_priority`] reports it after the spawn.
///
/// Windows and other platforms return `cmd` unchanged: Windows bakes the
/// class into the spawn ([`apply_spawn_low_priority`]).
#[must_use]
pub fn low_priority_argv(cmd: &[String]) -> Vec<String> {
    #[cfg(unix)]
    {
        // `shell()` never fails on unix (`/bin/sh`); the fallback only keeps
        // this argv builder infallible across the cfg shapes below.
        let shell = crate::proceso::shell()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "sh".to_string());
        let mut argv = vec![
            shell,
            "-c".to_string(),
            format!("renice {DEV_NICENESS} -p $$ >/dev/null 2>&1; exec \"$@\""),
            "relay-dev".to_string(),
        ];
        argv.extend(cmd.iter().cloned());
        argv
    }
    #[cfg(not(unix))]
    {
        cmd.to_vec()
    }
}

/// Lowers the spawned dev child to [`DEV_NICENESS`]: `renice` on the child
/// pid on Unix (already applied by [`low_priority_argv`], so this is the
/// fail-open check that reports when lowering was impossible), already
/// applied at spawn on Windows, unsupported elsewhere.
///
/// Fail-open by contract: the caller logs the `Err` note and launches
/// anyway; a dev is never refused over its own priority.
#[cfg(unix)]
pub fn lower_child_priority(pid: u32) -> Result<(), String> {
    let salida = std::process::Command::new("renice")
        // Bare value: absolute niceness on macOS and Linux alike (`-n`
        // increments on macOS, so a second call would stack to 20).
        .args(["10", "-p", &pid.to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| format!("renice not run: {e}"))?;
    if salida.status.success() {
        return Ok(());
    }
    let detalle = String::from_utf8_lossy(&salida.stderr).trim().to_string();
    Err(if detalle.is_empty() {
        format!("renice exited {}", salida.status)
    } else {
        detalle
    })
}

/// Low priority is baked into the spawn on Windows (see
/// [`apply_spawn_low_priority`): nothing left to do per child.
#[cfg(windows)]
pub fn lower_child_priority(_pid: u32) -> Result<(), String> {
    Ok(())
}

/// No per-child priority support on this platform: the caller logs the note
/// and launches anyway (fail-open).
#[cfg(not(any(unix, windows)))]
pub fn lower_child_priority(_pid: u32) -> Result<(), String> {
    Err("low priority not supported on this platform".to_string())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::{machine_cores, thread_env, threads_for, DEV_NICENESS, MIN_THREADS};

    #[test]
    fn ten_cores_over_three_devs_gives_three() {
        assert_eq!(threads_for(10, 3), 3);
    }

    #[test]
    fn two_cores_over_three_devs_floors_at_two() {
        assert_eq!(threads_for(2, 3), 2);
    }

    #[test]
    fn a_zero_quota_never_divides_by_zero() {
        assert_eq!(threads_for(8, 0), 8);
    }

    #[test]
    fn the_cap_covers_the_five_capped_variables() {
        let env = thread_env(3);
        let var = |k: &str| env.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
        assert_eq!(var("RAYON_NUM_THREADS").as_deref(), Some("3"));
        assert_eq!(var("CARGO_BUILD_JOBS").as_deref(), Some("3"));
        assert_eq!(var("OMP_NUM_THREADS").as_deref(), Some("3"));
        assert_eq!(var("MAKEFLAGS").as_deref(), Some("-j3"));
        assert_eq!(var("UV_THREADPOOL_SIZE").as_deref(), Some("3"));
        assert_eq!(DEV_NICENESS, 10);
        assert_eq!(MIN_THREADS, 2);
    }

    #[test]
    fn the_machine_reports_at_least_one_core() {
        assert!(machine_cores() >= 1);
    }

    /// The `sh` the wrapper execs through: the single owner's answer.
    #[cfg(unix)]
    fn shell_name() -> String {
        crate::proceso::shell()
            .expect("unix shell")
            .to_string_lossy()
            .into_owned()
    }

    /// Unix wraps the command so the child renices itself before execing:
    /// the original argv travels intact behind `"$@"`, so session watchers
    /// keep matching on it.
    #[test]
    #[cfg(unix)]
    fn the_unix_argv_self_renices_then_execs_the_command() {
        let cmd = vec!["env".to_string(), "A=1".to_string(), "opencode".to_string()];
        let argv = super::low_priority_argv(&cmd);
        assert_eq!(
            &argv[..4],
            [
                shell_name().as_str(),
                "-c",
                "renice 10 -p $$ >/dev/null 2>&1; exec \"$@\"",
                "relay-dev"
            ]
        );
        assert_eq!(&argv[4..], cmd.as_slice());
    }

    /// Off Unix the argv passes through: Windows bakes the class into the
    /// spawn instead.
    #[test]
    #[cfg(not(unix))]
    fn off_unix_the_argv_passes_through() {
        let cmd = vec!["opencode".to_string(), "run".to_string()];
        assert_eq!(super::low_priority_argv(&cmd), cmd);
    }

    /// macOS launches the dev through the self-renice wrapper, so the
    /// harness process starts at niceness 10 (one test per cfg).
    #[test]
    #[cfg(target_os = "macos")]
    fn macos_devs_launch_through_the_self_renice_wrapper() {
        let cmd = vec!["opencode".to_string(), "run".to_string()];
        let argv = super::low_priority_argv(&cmd);
        assert_eq!(
            &argv[..3],
            [
                shell_name().as_str(),
                "-c",
                "renice 10 -p $$ >/dev/null 2>&1; exec \"$@\""
            ]
        );
        assert_eq!(&argv[4..], cmd.as_slice());
    }

    /// Linux launches the dev through the self-renice wrapper, so the
    /// harness process starts at niceness 10 (one test per cfg).
    #[test]
    #[cfg(target_os = "linux")]
    fn linux_devs_launch_through_the_self_renice_wrapper() {
        let cmd = vec!["opencode".to_string(), "run".to_string()];
        let argv = super::low_priority_argv(&cmd);
        assert_eq!(
            &argv[..3],
            [
                shell_name().as_str(),
                "-c",
                "renice 10 -p $$ >/dev/null 2>&1; exec \"$@\""
            ]
        );
        assert_eq!(&argv[4..], cmd.as_slice());
    }

    /// Windows bakes below-normal priority into the spawn instead of
    /// wrapping the argv (one test per cfg; runs on Windows only).
    #[test]
    #[cfg(target_os = "windows")]
    fn windows_devs_launch_below_normal_without_an_argv_wrapper() {
        let cmd = vec!["opencode".to_string(), "run".to_string()];
        assert_eq!(super::low_priority_argv(&cmd), cmd);
        assert_eq!(crate::fs::BELOW_NORMAL_PRIORITY_CLASS, 0x0000_4000);
    }

    /// Unix: a spawned child reniced through [`super::lower_child_priority`]
    /// reads back at niceness 10, so the launcher check `ps -o nice=` holds.
    #[test]
    #[cfg(unix)]
    fn a_lowered_child_reads_back_at_niceness_ten() {
        let mut hijo = std::process::Command::new(crate::proceso::shell().expect("unix shell"))
            .args(["-c", "sleep 30"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn sleep");
        let pid = hijo.id();
        let rebaja = super::lower_child_priority(pid);
        let nice = std::process::Command::new("ps")
            .args(["-o", "nice=", "-p", &pid.to_string()])
            .stdin(std::process::Stdio::null())
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
        let _ = hijo.kill();
        let _ = hijo.wait();
        assert!(rebaja.is_ok(), "lowering an owned child works: {rebaja:?}");
        assert_eq!(nice.as_deref().unwrap_or(""), "10", "ps -o nice= reads 10");
    }

    /// Unix fail-open: lowering a pid that is gone (or never existed)
    /// reports a note instead of panicking, so the launcher can log it and
    /// launch anyway.
    #[test]
    #[cfg(unix)]
    fn lowering_a_missing_pid_reports_a_note() {
        assert!(super::lower_child_priority(u32::MAX).is_err());
    }

    /// Windows: the low-priority spawn flags are the documented below-normal
    /// class plus the own process group.
    #[test]
    #[cfg(windows)]
    fn the_windows_spawn_flags_match_the_documented_values() {
        assert_eq!(crate::fs::BELOW_NORMAL_PRIORITY_CLASS, 0x0000_4000);
        assert_eq!(crate::fs::CREATE_NEW_PROCESS_GROUP, 0x0000_0200);
        let mut cmd = std::process::Command::new("cmd");
        super::apply_spawn_low_priority(&mut cmd);
        assert!(super::lower_child_priority(1).is_ok());
    }
}
