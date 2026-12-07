//! Fenced-block parser and hand-editing flags.
#![forbid(unsafe_code)]

use super::{Block, Command};

fn is_fence(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("```") || t.starts_with("~~~")
}

/// Splits the report into fenced blocks, like the Python `parse`.
pub fn parse(text: &str) -> Vec<Block> {
    let mut blocks = vec![];
    let mut cur: Option<Block> = None;
    let mut before: Option<(usize, String)> = None;
    for (i, raw) in text.lines().enumerate() {
        let n = i + 1;
        if is_fence(raw) {
            if let Some(b) = cur.take() {
                blocks.push(b);
            } else {
                let mut b = Block {
                    start: n,
                    lines: vec![],
                    commands: vec![],
                };
                if let Some((bn, bt)) = before.take() {
                    if bt.starts_with("$ ") {
                        b.lines.push((bn, bt));
                    }
                }
                cur = Some(b);
            }
            continue;
        }
        match cur.as_mut() {
            Some(b) => b.lines.push((n, raw.to_string())),
            None => {
                if !raw.trim().is_empty() {
                    before = Some((n, raw.to_string()));
                }
            }
        }
    }
    if let Some(b) = cur.take() {
        blocks.push(b);
    }
    for b in &mut blocks {
        let mut pending: Option<usize> = None;
        let mut cont = false;
        for (n, raw) in &b.lines {
            if cont {
                if let Some(i) = pending {
                    let p = &mut b.commands[i];
                    p.cmd.push('\n');
                    p.cmd.push_str(raw);
                    cont = raw.trim_end().ends_with('\\');
                }
                continue;
            }
            if let Some(rest) = raw.strip_prefix("$ ") {
                b.commands.push(Command {
                    line: *n,
                    cmd: rest.to_string(),
                    expected: vec![],
                });
                pending = Some(b.commands.len() - 1);
                cont = raw.trim_end().ends_with('\\');
            } else if let Some(i) = pending {
                b.commands[i].expected.push(raw.clone());
            }
        }
    }
    blocks
}

/// `) ... ` marks (unittest `-v` prints them as real output), single pass.
fn strip_verbose_marks(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(i) = rest.find(") ... ") {
        out.push_str(&rest[..i]);
        out.push_str(") ");
        rest = &rest[i + 6..];
    }
    out.push_str(rest);
    match out.strip_suffix(") ...") {
        Some(t) => format!("{t}) "),
        None => out,
    }
}

/// Whether the line carries a hand-editing ellipsis after unittest marks.
fn has_ellipsis(line: &str) -> bool {
    let cs: Vec<char> = strip_verbose_marks(line).chars().collect();
    cs.iter().enumerate().any(|(i, c)| {
        *c == '…'
            || (*c == '.'
                && cs.get(i + 1) == Some(&'.')
                && cs.get(i + 2) == Some(&'.')
                && (i == 0 || cs[i - 1] != '.')
                && cs.get(i + 3) != Some(&'.'))
    })
}

/// Flags signs of hand editing, like the Python `static_flags`.
pub fn static_flags(blocks: &[Block]) -> Vec<String> {
    let mut flags = vec![];
    for b in blocks {
        if b.commands.is_empty() && b.lines.iter().any(|(_, t)| !t.trim().is_empty()) {
            flags.push(format!(
                "line {}: block has output but no '$ command' line",
                b.start
            ));
        }
        for (n, t) in &b.lines {
            if has_ellipsis(t) {
                let snip: String = t.trim().chars().take(100).collect();
                flags.push(format!("line {n}: ellipsis inside a block: {snip}"));
            }
        }
    }
    flags
}
