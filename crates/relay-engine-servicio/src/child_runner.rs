//! Child processes of the motor: the injected runner its steps launch
//! `relay` through, so tests can fake it.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What the child did.
#[derive(Debug)]
pub struct ChildOutcome {
    /// Process exit code (`124` when killed past the deadline).
    pub code: i32,
    /// Captured stdout plus stderr.
    pub output: String,
    /// Whether the child was killed past the deadline.
    pub timed_out: bool,
}

/// Runs a child. Injected: the live motor spawns the real one, tests fake it.
pub trait ChildRunner {
    /// Runs `argv` and waits at most `timeout_secs`.
    fn run_pass(&mut self, argv: &[String], timeout_secs: u64) -> Result<ChildOutcome, String>;
}

/// Real runner: spawns the child, drains both pipes while it runs and kills
/// it past the deadline. A kill failure still reports a timeout.
pub struct LiveRunner;

impl ChildRunner for LiveRunner {
    fn run_pass(&mut self, argv: &[String], timeout_secs: u64) -> Result<ChildOutcome, String> {
        let (program, args) = argv
            .split_first()
            .ok_or_else(|| "child needs argv".to_string())?;
        let mut child = Command::new(program)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("child did not spawn ({e})"))?;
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
                .map_err(|e| format!("child wait failed ({e})"))?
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
