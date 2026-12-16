//! `relay check_report <report> [--run] ...` (RUST-84A-1).
//!
//! Native front over [`relay_observe::check`]: parses the flags, reads the
//! report and prints the check output. `--run` executes the commands through
//! the shell (`sh -c`, found by `relay_core::proceso::shell`) with a
//! per-command timeout, like the Python did; a timeout or a mismatch reads
//! `timeout after Ns` / `DIFFERS` with the unified diff.
//!
//! Exit codes mirror the Python: 0 clean, 1 flagged or mismatched, 2 on
//! usage errors or an unreadable report. `--help` is not special here: it
//! falls into the usage error like the other native `resto` commands.
#![forbid(unsafe_code)]

use relay_observe::check::{run_report, Mask, Options, RunFail, Runner};
use std::sync::mpsc;
use std::time::Duration;

/// `sh -c` through the single shell owner, with a per-command timeout.
struct Shell {
    cwd: Option<String>,
    timeout: u64,
}

fn split_lines(text: &str) -> Vec<String> {
    let flat = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut v: Vec<String> = flat.split('\n').map(str::to_string).collect();
    if flat.ends_with('\n') {
        v.pop();
    }
    v
}

impl Runner for Shell {
    fn run(&self, cmd: &str, _cwd: Option<&str>, _timeout: u64) -> Result<Vec<String>, RunFail> {
        use std::io::Read;
        use std::process::{Command, Stdio};
        // No shell to run through (Windows without Git for Windows): name
        // the install on stderr, then read as a timeout like a spawn error.
        let shell = match relay_core::proceso::shell() {
            Ok(shell) => shell,
            Err(e) => {
                eprintln!("check_report: {e}");
                return Err(RunFail::Timeout);
            }
        };
        let mut child = Command::new(shell);
        child
            .arg("-c")
            .arg(cmd)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(d) = &self.cwd {
            child.current_dir(d);
        }
        let mut child = child.spawn().map_err(|_| RunFail::Timeout)?;
        let (mut so, mut se) = (child.stdout.take(), child.stderr.take());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let (mut o, mut e) = (String::new(), String::new());
            if let Some(s) = so.as_mut() {
                let _ = s.read_to_string(&mut o);
            }
            if let Some(s) = se.as_mut() {
                let _ = s.read_to_string(&mut e);
            }
            let _ = tx.send(format!("{o}{e}"));
        });
        match rx.recv_timeout(Duration::from_secs(self.timeout)) {
            Ok(text) => {
                let _ = child.wait();
                Ok(split_lines(&text))
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(RunFail::Timeout)
            }
        }
    }
}

fn uso() -> i32 {
    eprintln!("uso: relay check_report <reporte> [--run] [--only N...] [--cwd DIR] [--timeout SEG] [--mask REGEX...]");
    2
}

fn entero(valor: &str) -> Option<i64> {
    valor.trim().parse().ok()
}

/// Splits `--flag=value`; bare `--flag` takes the next argument.
fn valor(args: &[String], i: usize) -> Option<(String, usize)> {
    let a = &args[i];
    if let Some((_, v)) = a.split_once('=') {
        return Some((v.to_string(), i + 1));
    }
    let v = args.get(i + 1)?.clone();
    Some((v, i + 2))
}

/// Parses the `resto` arguments into the report path and check options.
fn analizar(args: &[String]) -> Option<(String, Options)> {
    let mut reporte: Option<String> = None;
    let mut opts = Options {
        run: false,
        only: vec![],
        cwd: None,
        timeout_secs: 600,
        masks: vec![],
    };
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--run" {
            opts.run = true;
            i += 1;
        } else if a == "--only" || a.starts_with("--only=") {
            let (primero, mut j) = if let Some(v) = a.strip_prefix("--only=") {
                (v.to_string(), i + 1)
            } else {
                let (v, j) = valor(args, i)?;
                (v, j)
            };
            let mut nums = vec![entero(&primero)? as usize];
            while let Some(n) = args.get(j) {
                if n.starts_with("--") {
                    break;
                }
                nums.push(entero(n)? as usize);
                j += 1;
            }
            opts.only = nums;
            i = j;
        } else if a == "--cwd" || a.starts_with("--cwd=") {
            let (v, j) = valor(args, i)?;
            opts.cwd = Some(v);
            i = j;
        } else if a == "--timeout" || a.starts_with("--timeout=") {
            let (v, j) = valor(args, i)?;
            opts.timeout_secs = entero(&v)?.max(0) as u64;
            i = j;
        } else if a == "--mask" || a.starts_with("--mask=") {
            let (v, j) = valor(args, i)?;
            opts.masks.push(Mask::compile(&v));
            i = j;
        } else if a.starts_with("--") {
            return None;
        } else {
            if reporte.is_some() {
                return None;
            }
            reporte = Some(a.clone());
            i += 1;
        }
    }
    Some((reporte?, opts))
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    let Some((reporte, opts)) = analizar(args) else {
        return uso();
    };
    let texto = match std::fs::read(&reporte) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(t) => t,
            Err(_) => {
                eprintln!("check_report: {reporte} is not valid UTF-8");
                return 1;
            }
        },
        Err(e) => {
            eprintln!("cannot read {reporte}: {e}");
            return 2;
        }
    };
    let runner = Shell {
        cwd: opts.cwd.clone(),
        timeout: opts.timeout_secs,
    };
    let (salida, codigo) = run_report(&texto, &opts, &runner);
    print!("{salida}");
    codigo
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn bad_arguments_exit_2_without_touching_anything() {
        assert_eq!(run(&a(&[])), 2);
        assert_eq!(run(&a(&["--run"])), 2);
        assert_eq!(run(&a(&["r.md", "extra.md"])), 2);
        assert_eq!(run(&a(&["r.md", "--ayuda"])), 2);
        assert_eq!(run(&a(&["r.md", "--timeout"])), 2);
        assert_eq!(run(&a(&["r.md", "--timeout", "mucho"])), 2);
        assert_eq!(run(&a(&["r.md", "--only"])), 2);
        assert_eq!(run(&a(&["r.md", "--only", "dos"])), 2);
        assert_eq!(run(&a(&["r.md", "--mask"])), 2);
        assert_eq!(run(&a(&["r.md", "--no-such-report"])), 2);
    }

    #[test]
    fn missing_report_exits_2() {
        assert_eq!(run(&a(&["/no/such/report.md"])), 2);
    }

    #[test]
    fn clean_report_exits_0_and_flags_exit_1() {
        let dir = std::env::temp_dir();
        let limpio = dir.join("check_report_limpio.md");
        let sucio = dir.join("check_report_sucio.md");
        std::fs::write(&limpio, "```\n$ echo hi\nhi\n```\n").expect("write");
        std::fs::write(&sucio, "```\n$ echo hi\nhi\n```\n\n```\nplan...\n```\n").expect("write");
        assert_eq!(run(&a(&[&limpio.display().to_string()])), 0);
        assert_eq!(run(&a(&[&sucio.display().to_string()])), 1);
        let _ = std::fs::remove_file(limpio);
        let _ = std::fs::remove_file(sucio);
    }

    #[test]
    fn rerun_matches_a_real_command() {
        let dir = std::env::temp_dir();
        let path = dir.join("check_report_run.md");
        std::fs::write(&path, "```\n$ echo hi\nhi\n```\n").expect("write");
        assert_eq!(run(&a(&[&path.display().to_string(), "--run"])), 0);
        let _ = std::fs::remove_file(path);
    }
}
