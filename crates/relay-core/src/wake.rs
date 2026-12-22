//! Sleep assertion and wall-clock gap (MAQUINA-DESPIERTA-Y-DISCO).
//!
//! The single owner of "keep the machine awake while work remains": every
//! `cfg` for this concern lives here, so no caller names the OS it runs
//! on. On macOS the hold is a detached `caffeinate -i -w <pid>` watching
//! the caller's pid (it exits on its own when the watcher dies, so a
//! crashed motor never holds the machine forever). Everywhere else the
//! hold is a documented no-op: Windows would call
//! `SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)` from its
//! own module here, which does not exist yet.

use std::path::PathBuf;

/// Fixed slack over the scheduled wait between ticks, in seconds. It
/// covers the pass itself and scheduler jitter. Only an uncovered jump
/// beyond the scheduled wait plus this margin reads as a suspension,
/// and only that excess shifts deadlines: the scheduled wait is the
/// motor's own pause, not sleep.
pub const SUSPEND_MARGIN_SECS: f64 = 120.0;

/// Seconds between two ticks (`ahora - ultimo`); negative when the clock
/// stepped back.
#[must_use]
pub fn sleep_gap_secs(last: f64, now: f64) -> f64 {
    now - last
}

/// Suspension span to shift deadlines by: only the part of the
/// wall-clock gap that exceeds the scheduled wait between ticks
/// (`scheduled_wait_s`, decided by the caller) plus
/// [`SUSPEND_MARGIN_SECS`], minus the sleep the platform source already
/// accounts for. `None` when that excess is not positive: the normal
/// wait between passes is not a suspension.
#[must_use]
pub fn suspend_span(
    last: f64,
    now: f64,
    covered_sleep_secs: f64,
    scheduled_wait_s: f64,
) -> Option<f64> {
    let uncovered = sleep_gap_secs(last, now) - covered_sleep_secs.max(0.0);
    let excess = uncovered - scheduled_wait_s.max(0.0) - SUSPEND_MARGIN_SECS;
    (excess > 0.0).then_some(excess)
}

/// A held sleep assertion. The fake in tests records the calls; the file
/// back below spawns the platform process.
pub trait SleepHold {
    /// Asserts against sleep while `pid` lives.
    fn hold(&mut self, pid: u32);
    /// Releases the assertion.
    fn release(&mut self);
    /// Whether the assertion is currently held.
    fn is_held(&self) -> bool;
}

/// Drives `hold` from pending work: holds while `busy`, releases when idle.
pub fn sync_hold(hold: &mut dyn SleepHold, busy: bool, pid: u32) {
    if busy {
        if !hold.is_held() {
            hold.hold(pid);
        }
    } else if hold.is_held() {
        hold.release();
    }
}

/// Latch of the platform hold, next to the motor state.
fn latch_path(casa: &std::path::Path) -> PathBuf {
    casa.join("motor").join("vigilia.json")
}

/// Reads the latched holder pid; `None` without a latch or without a pid.
fn latched_pid(latch: &std::path::Path) -> Option<i32> {
    let text = std::fs::read_to_string(latch).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value
        .get("pid")?
        .as_i64()
        .and_then(|p| i32::try_from(p).ok())
}

/// File-backed [`SleepHold`] the motor keeps across ticks: the latch
/// records the `caffeinate` pid, so a new process each tick still manages
/// the one assertion. A dead latch is adopted, never doubles.
pub struct FileHold {
    latch: PathBuf,
    held: bool,
}

impl FileHold {
    /// Opens the hold of `casa`: held when the latched pid still lives.
    #[must_use]
    pub fn for_casa(casa: &std::path::Path) -> Self {
        let latch = latch_path(casa);
        let held = latched_pid(&latch).is_some_and(crate::proceso::viva);
        Self { latch, held }
    }

    /// Spawns the platform assertion watching `pid`; the detached child
    /// outlives this process on purpose (it exits with the watched pid).
    /// `None` off macOS (documented no-op) or when the spawn fails.
    fn spawn(pid: u32) -> Option<i32> {
        #[cfg(target_os = "macos")]
        {
            let mut cmd = std::process::Command::new("caffeinate");
            cmd.args(["-i", "-w", &pid.to_string()]);
            cmd.stdin(std::process::Stdio::null());
            cmd.stdout(std::process::Stdio::null());
            cmd.stderr(std::process::Stdio::null());
            crate::proceso::detach(&mut cmd);
            let child = crate::proceso::soltar(&mut cmd).ok()?;
            i32::try_from(child).ok()
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = pid;
            None
        }
    }

    fn write_latch(&self, pid: i32) {
        let _ = crate::fs::write_atomic(&self.latch, format!("{{\"pid\":{pid}}}"));
    }
}

impl SleepHold for FileHold {
    fn hold(&mut self, pid: u32) {
        if self.held {
            return;
        }
        // A meanwhile-dead latch is adopted: the pid check in the
        // constructor already read it as gone, so a fresh spawn replaces it.
        if let Some(child) = Self::spawn(pid) {
            self.write_latch(child);
            self.held = true;
        }
    }

    fn release(&mut self) {
        if let Some(pid) = latched_pid(&self.latch) {
            crate::proceso::senal_suave(pid);
            // Reap our own child when it was ours: no zombie per episode.
            crate::proceso::reap_child(pid);
        }
        let _ = std::fs::remove_file(&self.latch);
        self.held = false;
    }

    fn is_held(&self) -> bool {
        self.held
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    use super::*;

    struct Fake {
        held: bool,
        holds: usize,
        releases: usize,
    }

    impl SleepHold for Fake {
        fn hold(&mut self, _pid: u32) {
            self.holds += 1;
            self.held = true;
        }
        fn release(&mut self) {
            self.releases += 1;
            self.held = false;
        }
        fn is_held(&self) -> bool {
            self.held
        }
    }

    #[test]
    fn hold_while_busy_releases_when_idle() {
        let mut fake = Fake {
            held: false,
            holds: 0,
            releases: 0,
        };
        sync_hold(&mut fake, true, 1);
        sync_hold(&mut fake, true, 1);
        assert!(fake.is_held());
        assert_eq!(fake.holds, 1, "one hold while work remains");
        sync_hold(&mut fake, false, 1);
        sync_hold(&mut fake, false, 1);
        assert!(!fake.is_held());
        assert_eq!(fake.releases, 1, "one release when idle");
    }

    #[test]
    fn short_gaps_are_no_suspension() {
        assert_eq!(suspend_span(100.0, 200.0, 0.0, 600.0), None);
        assert_eq!(suspend_span(200.0, 100.0, 0.0, 600.0), None);
        // Fully accounted by the platform source: not a hidden sleep.
        assert_eq!(suspend_span(0.0, 9000.0, 9000.0, 600.0), None);
    }

    #[test]
    fn normal_scheduled_wait_is_no_suspension() {
        // A 602 s jump after a 600 s scheduled wait is the motor's own
        // pause plus jitter, not a slept machine: nothing shifts.
        assert_eq!(suspend_span(0.0, 602.0, 0.0, 600.0), None);
        // The boundary: wait plus margin exactly is still no suspension.
        assert_eq!(
            suspend_span(0.0, 600.0 + SUSPEND_MARGIN_SECS, 0.0, 600.0),
            None
        );
        assert_eq!(
            suspend_span(0.0, 600.0 + SUSPEND_MARGIN_SECS + 1.0, 0.0, 600.0),
            Some(1.0)
        );
    }

    #[test]
    fn suspension_shifts_only_the_excess() {
        // 9000 s against a 600 s wait shifts only the excess over the
        // wait plus margin: 9000 - 600 - 120.
        assert_eq!(suspend_span(0.0, 9000.0, 0.0, 600.0), Some(8280.0));
        // Partially covered: only the hidden rest beyond wait plus
        // margin shifts deadlines.
        assert_eq!(suspend_span(0.0, 9000.0, 3600.0, 600.0), Some(4680.0));
    }

    #[test]
    fn threshold_moves_with_scheduled_wait() {
        // The same 300 s jump is a suspension after a short scheduled
        // wait and the normal pause after a long one.
        assert_eq!(suspend_span(0.0, 300.0, 0.0, 60.0), Some(120.0));
        assert_eq!(suspend_span(0.0, 300.0, 0.0, 600.0), None);
    }

    #[test]
    fn dead_latch_releases_cleanly() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("motor")).expect("motor");
        let latch = dir.path().join("motor").join("vigilia.json");
        std::fs::write(&latch, r#"{"pid":2147483647}"#).expect("latch");
        let mut hold = FileHold::for_casa(dir.path());
        assert!(!hold.is_held(), "a surely-dead pid never reads as held");
        hold.release();
        assert!(!latch.exists(), "release removes the latch");
    }
}
