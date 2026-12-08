//! `--run` execution: re-runs each command and reports the outcome.
#![forbid(unsafe_code)]

use super::blocks::{parse, static_flags};
use super::diff::unified_diff;
use super::mask::normalize;
use super::{Command, Options, RunFail, Runner};

/// One command re-run, like the Python `rerun`.
fn rerun(cmd: &Command, opts: &Options, runner: &dyn Runner) -> (bool, String) {
    let got = match runner.run(&cmd.cmd, opts.cwd.as_deref(), opts.timeout_secs) {
        Ok(lines) => lines,
        Err(RunFail::Timeout) => return (false, format!("timeout after {}s", opts.timeout_secs)),
    };
    match unified_diff(
        &normalize(&cmd.expected, &opts.masks),
        &normalize(&got, &opts.masks),
    ) {
        None => (true, String::new()),
        Some(detail) => (false, detail),
    }
}

/// Runs the whole report check; returns the stdout text and the exit code.
pub fn run_report(text: &str, opts: &Options, runner: &dyn Runner) -> (String, i32) {
    let blocks = parse(text);
    let commands: Vec<&Command> = blocks.iter().flat_map(|b| &b.commands).collect();
    let mut lines = vec![format!(
        "{} blocks, {} commands",
        blocks.len(),
        commands.len()
    )];
    for (i, c) in commands.iter().enumerate() {
        let first = c.cmd.split('\n').next().unwrap_or("");
        let more = if c.cmd.contains('\n') {
            " (continues)"
        } else {
            ""
        };
        lines.push(format!(
            "  [{}] line {}: $ {first}{more}  ({} output lines)",
            i + 1,
            c.line,
            c.expected.len()
        ));
    }
    let mut bad = 0;
    let flags = static_flags(&blocks);
    if !flags.is_empty() {
        lines.push(String::new());
        lines.push("flags:".to_string());
        for f in &flags {
            lines.push(format!("  {f}"));
        }
        bad += flags.len();
    }
    if opts.run {
        lines.push(String::new());
        lines.push("re-run:".to_string());
        for (i, c) in commands.iter().enumerate() {
            if !opts.only.is_empty() && !opts.only.contains(&(i + 1)) {
                continue;
            }
            let (ok, detail) = rerun(c, opts, runner);
            lines.push(format!(
                "  [{}] {}",
                i + 1,
                if ok { "MATCH" } else { "DIFFERS" }
            ));
            if !ok {
                bad += 1;
                for dl in detail.split('\n') {
                    lines.push(format!("    {dl}"));
                }
            }
        }
    }
    lines.push(String::new());
    (lines.join("\n"), if bad > 0 { 1 } else { 0 })
}
