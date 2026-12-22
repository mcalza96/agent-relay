//! `check_report` parity (RUST-84A-1): the Rust matches the captured Python.
//!
//! The `parity_*` snapshots pin the Python output over `fixtures/report.md`
//! (captured before deleting `scripts/observe/check_report.py`); the unit
//! tests port `scripts/tests/integration/observe/test_check_report.py`.
#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_observe::check::{
    normalize, parse, run_report, static_flags, Mask, Options, RunFail, Runner,
};
use std::collections::HashMap;
use std::path::PathBuf;

fn report() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("report.md");
    std::fs::read_to_string(path).expect("report fixture")
}

fn opts(run: bool, only: &[usize], masks: &[&str], timeout_secs: u64) -> Options {
    Options {
        run,
        only: only.to_vec(),
        cwd: None,
        timeout_secs,
        masks: masks.iter().map(|m| Mask::compile(m)).collect(),
    }
}

/// Canned outputs; unknown commands fail the way a shell would.
struct Fake {
    out: HashMap<String, Vec<String>>,
    timeout: bool,
}

impl Fake {
    fn outputs(pairs: &[(&str, &[&str])]) -> Fake {
        Fake {
            out: pairs
                .iter()
                .map(|(c, ls)| (c.to_string(), ls.iter().map(|l| l.to_string()).collect()))
                .collect(),
            timeout: false,
        }
    }
}

impl Runner for Fake {
    fn run(
        &self,
        cmd: &str,
        _cwd: Option<&str>,
        _timeout_secs: u64,
    ) -> Result<Vec<String>, RunFail> {
        if self.timeout {
            return Err(RunFail::Timeout);
        }
        Ok(self
            .out
            .get(cmd)
            .cloned()
            .unwrap_or_else(|| vec![format!("{cmd}: command not found")]))
    }
}

struct NoRun;

impl Runner for NoRun {
    fn run(&self, _cmd: &str, _cwd: Option<&str>, _t: u64) -> Result<Vec<String>, RunFail> {
        panic!("without --run nothing may execute")
    }
}

/// Real shell runner with a timeout, for the parity snapshots only. The
/// shell comes from `proceso::shell()` — a bare `bash` is the WSL stub
/// on the Windows runner ("no installed distributions").
struct Shell;

impl Runner for Shell {
    fn run(&self, cmd: &str, cwd: Option<&str>, timeout_secs: u64) -> Result<Vec<String>, RunFail> {
        use std::io::Read;
        use std::process::{Command as Proc, Stdio};
        use std::time::Duration;
        let shell = relay_core::proceso::shell().map_err(|_| RunFail::Timeout)?;
        let mut child = Proc::new(shell);
        child
            .arg("-c")
            .arg(cmd)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(d) = cwd {
            child.current_dir(d);
        }
        let mut child = child.spawn().map_err(|_| RunFail::Timeout)?;
        let (mut so, mut se) = (child.stdout.take(), child.stderr.take());
        let (tx, rx) = std::sync::mpsc::channel();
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
        match rx.recv_timeout(Duration::from_secs(timeout_secs)) {
            Ok(text) => {
                let _ = child.wait();
                let flat = text.replace("\r\n", "\n").replace('\r', "\n");
                let mut v: Vec<String> = flat.split('\n').map(str::to_string).collect();
                if flat.ends_with('\n') {
                    v.pop();
                }
                Ok(v)
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(RunFail::Timeout)
            }
        }
    }
}

// --- Parity snapshots: Rust output equals the captured Python output ---

#[test]
fn parity_plain_matches_python() {
    let (out, code) = run_report(&report(), &opts(false, &[], &[], 60), &Shell);
    assert_eq!(code, 1);
    insta::assert_snapshot!("parity_plain", out);
}

#[test]
fn parity_run_matches_python() {
    let (out, code) = run_report(&report(), &opts(true, &[], &[], 60), &Shell);
    assert_eq!(code, 1);
    insta::assert_snapshot!("parity_run", out);
}

#[test]
fn parity_run_only_2_matches_python() {
    let (out, code) = run_report(&report(), &opts(true, &[2], &[], 60), &Shell);
    assert_eq!(code, 1);
    insta::assert_snapshot!("parity_run_only_2", out);
}

#[test]
fn parity_run_mask_matches_python() {
    let (out, code) = run_report(&report(), &opts(true, &[], &["in [0-9.]+s"], 60), &Shell);
    assert_eq!(code, 1);
    insta::assert_snapshot!("parity_run_mask", out);
}

// --- Parse (ports test_check_report.py::Parse) ---

const PY_REPORT: &str = "# Report\n\n```\n$ echo hello\nhello\n$ printf 'a\\nb\\n'\na\nb\n```\n\nText outside blocks is ignored... even with ellipsis.\n\n```\n$ echo one \\\n  two\none two\n```\n";

fn py_cmds() -> Vec<relay_observe::check::Command> {
    parse(PY_REPORT)
        .into_iter()
        .flat_map(|b| b.commands)
        .collect()
}

#[test]
fn commands_and_outputs() {
    let cmds = py_cmds();
    let got: Vec<&str> = cmds.iter().take(2).map(|c| c.cmd.as_str()).collect();
    assert_eq!(got, ["echo hello", "printf 'a\\nb\\n'"]);
    assert_eq!(cmds[0].expected, ["hello"]);
    assert_eq!(cmds[1].expected, ["a", "b"]);
}

#[test]
fn line_continuation() {
    let cmds = py_cmds();
    assert_eq!(cmds[2].cmd, "echo one \\\n  two");
    assert_eq!(cmds[2].expected, ["one two"]);
}

#[test]
fn command_on_the_line_before_the_fence() {
    let cmds: Vec<_> = parse("$ echo hi\n\n```\nhi\n```\n")
        .into_iter()
        .flat_map(|b| b.commands)
        .collect();
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].cmd, "echo hi");
    assert_eq!(cmds[0].expected, ["hi"]);
}

#[test]
fn prose_before_the_fence_is_not_a_command() {
    let blocks = parse("Output:\n```\nhi\n```\n");
    assert!(blocks[0].commands.is_empty());
}

#[test]
fn unclosed_fence_is_kept() {
    assert_eq!(parse("```\n$ echo x\nx\n").len(), 1);
}

// --- Static flags (ports test_check_report.py::StaticFlags) ---

#[test]
fn clean_report_has_no_flags() {
    assert!(static_flags(&parse(PY_REPORT)).is_empty());
}

#[test]
fn ellipsis_inside_block_is_flagged() {
    let flags = static_flags(&parse("```\n$ cat f.py\ndef f(): ...\n```\n"));
    assert_eq!(flags.len(), 1);
    assert!(flags[0].contains("ellipsis"));
}

#[test]
fn unicode_ellipsis_is_flagged() {
    assert_eq!(static_flags(&parse("```\n$ ls\na…\n```\n")).len(), 1);
}

#[test]
fn unittest_dots_are_not_flagged() {
    assert!(static_flags(&parse("```\n$ t\n..........\nOK\n```\n")).is_empty());
}

#[test]
fn unittest_verbose_lines_are_not_flagged() {
    let text = "```\n$ t -v\ntest_a (m.C.test_a) ... ok\ntest_b (m.C.test_b) ...\nOK\n```\n";
    assert!(static_flags(&parse(text)).is_empty());
}

#[test]
fn ellipsis_after_verbose_marker_is_still_flagged() {
    let text = "```\n$ t -v\ntest_a (m.C.test_a) ... ok, then ...\n```\n";
    assert_eq!(static_flags(&parse(text)).len(), 1);
}

#[test]
fn block_without_command_is_flagged() {
    let flags = static_flags(&parse("```\n-rw-r--r-- 1 u u 17496 f.py\n```\n"));
    assert!(flags[0].contains("no '$ command'"));
}

// --- Re-run (ports test_check_report.py::Rerun) ---

fn rerun_outputs() -> Fake {
    Fake::outputs(&[
        ("echo hello", &["hello"]),
        ("printf 'a\\nb\\n'", &["a", "b"]),
        ("echo one \\\n  two", &["one two"]),
    ])
}

#[test]
fn all_match() {
    let (out, code) = run_report(PY_REPORT, &opts(true, &[], &[], 60), &rerun_outputs());
    assert_eq!(code, 0, "{out}");
    assert_eq!(out.matches("MATCH").count(), 3);
}

#[test]
fn edited_output_differs() {
    let text = "```\n$ echo hello\nhola\n```\n";
    let (out, code) = run_report(text, &opts(true, &[], &[], 60), &rerun_outputs());
    assert_eq!(code, 1);
    assert!(out.contains("DIFFERS"));
    assert!(out.contains("-hola"));
    assert!(out.contains("+hello"));
}

#[test]
fn mask_hides_volatile_parts() {
    let text = "```\n$ echo 'Ran 3 tests in 1.234s'\nRan 3 tests in 9.999s\n```\n";
    let fake = Fake::outputs(&[("echo 'Ran 3 tests in 1.234s'", &["Ran 3 tests in 1.234s"])]);
    assert_eq!(run_report(text, &opts(true, &[], &[], 60), &fake).1, 1);
    let (out, code) = run_report(text, &opts(true, &[], &["in [0-9.]+s"], 60), &fake);
    assert_eq!(code, 0, "{out}");
}

#[test]
fn only_runs_the_selected_command() {
    let text = "```\n$ echo a\nWRONG\n$ echo b\nb\n```\n";
    let fake = Fake::outputs(&[("echo a", &["a"]), ("echo b", &["b"])]);
    let (out, code) = run_report(text, &opts(true, &[2], &[], 60), &fake);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("[1] DIFFERS"));
}

#[test]
fn without_run_nothing_is_executed() {
    let (out, code) = run_report(
        "```\n$ echo hi\nhi\n```\n",
        &opts(false, &[], &[], 60),
        &NoRun,
    );
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("re-run"));
}

#[test]
fn timeout_reports_like_python() {
    let text = "```\n$ sleep 30\n```\n";
    let o = opts(true, &[], &[], 60);
    let fake = Fake {
        out: HashMap::new(),
        timeout: true,
    };
    let (out, code) = run_report(text, &o, &fake);
    assert_eq!(code, 1);
    assert!(out.contains("timeout after 60s"));
}

#[test]
fn normalize_strips_and_masks() {
    let lines = [
        "  padded  ".to_string(),
        "in 1.5s".to_string(),
        String::new(),
    ];
    assert_eq!(normalize(&lines, &[]), ["  padded", "in 1.5s"]);
    assert_eq!(
        normalize(&lines, &[Mask::compile("in [0-9.]+s")]),
        ["  padded", "<MASK>"]
    );
}
