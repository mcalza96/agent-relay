//! Legacy Python pass as one motor tick step (RUST-53A2).
//!
//! The motor now owns the background job. Until every step of the Python
//! pass has its own ticket, the tick runs the pass as a child
//! (`relay barrido --pass`), appends its output to the motor log and turns
//! a failure into one alarm to the PO. No Python logic moves here: the
//! child runner is injected, so the tick test fakes it.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long the child pass may run before it is killed.
pub const LEGACY_TIMEOUT_SECS: u64 = 600;

/// Alarm event of a failed legacy pass.
pub const LEGACY_EVENT: &str = "motor-legacy";

/// Latch file (machine-wide) of the legacy alarm, under `<casa>/motor/`.
/// Same shape as the silence latch: one alarm per episode, cleared silently.
pub const LEGACY_LATCH: &str = "legacy.json";

/// What the child pass did.
#[derive(Debug)]
pub struct ChildOutcome {
    /// Process exit code (`124` when killed past the deadline).
    pub code: i32,
    /// Captured stdout plus stderr.
    pub output: String,
    /// Whether the child was killed past the deadline.
    pub timed_out: bool,
}

/// Runs the legacy pass. Injected: the live motor spawns the real child,
/// the tick test fakes it.
pub trait ChildRunner {
    /// Runs `argv` and waits at most `timeout_secs`.
    fn run_pass(&mut self, argv: &[String], timeout_secs: u64) -> Result<ChildOutcome, String>;
}

/// The pass as seen by the tick: runner, child argv and deadline.
pub struct LegacyPass<'a> {
    /// Injected child runner.
    pub runner: &'a mut dyn ChildRunner,
    /// Child argv, usually `[relay, "barrido", "--pass"]`.
    pub argv: Vec<String>,
    /// Seconds before the child is killed.
    pub timeout_secs: u64,
}

/// Real runner: spawns the child, drains both pipes while it runs and kills
/// it past the deadline. A kill failure still reports a timeout.
pub struct LiveRunner;

impl ChildRunner for LiveRunner {
    fn run_pass(&mut self, argv: &[String], timeout_secs: u64) -> Result<ChildOutcome, String> {
        let (program, args) = argv
            .split_first()
            .ok_or_else(|| "legacy pass needs argv".to_string())?;
        let mut child = Command::new(program)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("legacy pass did not spawn ({e})"))?;
        let mut taken_out = child.stdout.take();
        let mut taken_err = child.stderr.take();
        let out_reader = std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(ref mut pipe) = taken_out {
                let _ = pipe.read_to_string(&mut text);
            }
            text
        });
        let err_reader = std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(ref mut pipe) = taken_err {
                let _ = pipe.read_to_string(&mut text);
            }
            text
        });
        let deadline = Instant::now() + Duration::from_secs(timeout_secs.max(1));
        loop {
            match child
                .try_wait()
                .map_err(|e| format!("legacy pass wait failed ({e})"))?
            {
                Some(status) => {
                    let mut output = out_reader.join().unwrap_or_default();
                    output.push_str(&err_reader.join().unwrap_or_default());
                    return Ok(ChildOutcome {
                        code: status.code().unwrap_or(1),
                        output,
                        timed_out: false,
                    });
                }
                None if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let mut output = out_reader.join().unwrap_or_default();
                    output.push_str(&err_reader.join().unwrap_or_default());
                    return Ok(ChildOutcome {
                        code: 124,
                        output,
                        timed_out: true,
                    });
                }
                None => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }
}

/// Whether the legacy alarm is open.
fn latch_open(latch: &Path) -> bool {
    std::fs::read_to_string(latch)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value.get("warned")?.as_bool())
        .unwrap_or(false)
}

/// Best-effort latch write; a failure never stops the tick.
fn set_latch(latch: &Path, open: bool) {
    if let Some(parent) = latch.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    let tmp = latch.with_extension("tmp");
    if std::fs::write(&tmp, serde_json::json!({"warned": open}).to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, latch);
    }
}

/// Best-effort log append; a failure never stops the tick.
fn append_log(log: &Path, output: &str) {
    use std::io::Write;
    if let Some(parent) = log.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
    else {
        return;
    };
    let _ = writeln!(file, "{output}");
}

/// One legacy step: runs the child, appends its output to the motor log and
/// turns a failure (spawn error, exit code, timeout) into one latched alarm.
/// Returns alarms fired (0 or 1).
pub fn run_step(
    runner: &mut dyn ChildRunner,
    argv: &[String],
    timeout_secs: u64,
    log: &Path,
    latch: &Path,
    alarm: &mut dyn FnMut(&str, &str),
) -> u32 {
    let outcome = match runner.run_pass(argv, timeout_secs) {
        Ok(done) => done,
        Err(text) => ChildOutcome {
            code: 127,
            output: text,
            timed_out: false,
        },
    };
    append_log(log, &outcome.output);
    if !outcome.timed_out && outcome.code == 0 {
        set_latch(latch, false);
        return 0;
    }
    if latch_open(latch) {
        return 0;
    }
    set_latch(latch, true);
    if outcome.timed_out {
        alarm(
            LEGACY_EVENT,
            &format!("[notice] check the motor: the legacy pass timed out after {timeout_secs}s"),
        );
    } else {
        alarm(
            LEGACY_EVENT,
            &format!(
                "[notice] check the motor: the legacy pass failed (exit {})",
                outcome.code
            ),
        );
    }
    1
}
