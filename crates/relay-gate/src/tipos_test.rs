//! Test types (D-334): a pure check over the unified diff.
//!
//! Three rejections over what the delivery adds, language-agnostic
//! (D-150): no parser, only path and text patterns for `.rs`,
//! `.py`, `.ts` and `.js`. It decides over the diff, not the tree, and
//! does not self-activate: it exposes [`check`] for the gate to call.

/// One rejection of the check: rule, `path:line` and how to fix it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection {
    /// 1 = new test without a paired module, 2 = name with id, 3 = sleep/subprocess in a unitary path.
    pub rule: u8,
    /// Path as it appears in the diff (without the `b/` of the header).
    pub path: String,
    /// New (`+`) line of the diff; 1 for a new file.
    pub line: u32,
    /// Quotes the rule, the `path:line` and how to fix it.
    pub message: String,
}

/// File of the diff: path and whether it is added (`new file mode` or `--- /dev/null`).
struct DiffFile {
    path: String,
    is_new: bool,
}

/// Added (`+`, without the `+`) line: file, new line number and text.
struct AddedLine {
    path: String,
    line: u32,
    text: String,
}

/// Current path of a `diff --git a/X b/Y` header (same cut as Python).
fn header_path(header: &str) -> String {
    let rest = header.trim_start_matches("diff --git ");
    let after_a = rest.strip_prefix("a/").unwrap_or(rest);
    after_a.split(" b/").next().unwrap_or(after_a).to_string()
}

/// Path that looks like a test: `test*`, `*_test.*`, `tests/`, `*.test.*`, `*.spec.*`.
fn is_test_path(path: &str) -> bool {
    let lower = path.to_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(lower.as_str());
    if name.starts_with("test") || name.contains("_test.") {
        return true;
    }
    lower.starts_with("tests/")
        || lower.contains("/tests/")
        || lower.contains(".test.")
        || lower.contains(".spec.")
}

/// Unitary path: `unit/`, `unitario` or `*_unit*` in the name.
fn is_unitary_path(path: &str) -> bool {
    let lower = path.to_lowercase();
    if lower.starts_with("unit/") || lower.contains("/unit/") || lower.contains("unitario") {
        return true;
    }
    let name = lower.rsplit('/').next().unwrap_or(lower.as_str());
    name.starts_with("unit") || name.contains("_unit")
}

/// Extensions with patterns (D-150): `.rs`, `.py`, `.ts`, `.js`.
fn is_source_extension(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.ends_with(".rs")
        || lower.ends_with(".py")
        || lower.ends_with(".ts")
        || lower.ends_with(".js")
}

fn is_boundary_byte(b: u8) -> bool {
    !(b.is_ascii_alphanumeric() || b == b'_')
}

/// `word` surrounded by boundaries (or edges): `exec` does not match `execute`.
fn has_word(line: &str, word: &str) -> bool {
    let bytes = line.as_bytes();
    let mut start = 0;
    while start + word.len() <= bytes.len() {
        let Some(rel) = line[start..].find(word) else {
            return false;
        };
        let i = start + rel;
        let before = i == 0 || is_boundary_byte(bytes[i - 1]);
        let after = i + word.len() == bytes.len() || is_boundary_byte(bytes[i + word.len()]);
        if before && after {
            return true;
        }
        start = i + 1;
    }
    false
}

/// Defined name of a definition line (D-334 point 2 is about the TEST NAME):
/// the identifier right after `fn`/`def`/`class`/`function`, or the first
/// string argument of `test(`/`it(`/`describe(` (with or without a space
/// before the paren). An id in a comment or anywhere else in the line is
/// NOT the defined name, so it never fires. `None` when the line defines
/// nothing.
fn defined_name(line: &str) -> Option<String> {
    for keyword in ["fn ", "def ", "class ", "function "] {
        if let Some(i) = line.find(keyword) {
            let after = line[i + keyword.len()..].trim_start();
            let name: String = after
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
                .collect();
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    for keyword in ["test", "it", "describe"] {
        let mut search = line;
        let mut base = 0;
        while let Some(rel) = search.find(keyword) {
            let i = base + rel;
            let before_ok = match line[..i].chars().next_back() {
                None => true,
                Some(c) => !c.is_alphanumeric() && c != '_',
            };
            let mut rest = line[i + keyword.len()..].trim_start();
            if before_ok && rest.starts_with('(') {
                rest = rest[1..].trim_start();
                if let Some(quote) = rest.chars().next() {
                    if quote == '\'' || quote == '"' || quote == '`' {
                        if let Some(end) = rest[1..].find(quote) {
                            return Some(rest[1..1 + end].to_string());
                        }
                    }
                }
                return None;
            }
            let advance = rel + keyword.len();
            search = &search[advance..];
            base += advance;
        }
    }
    None
}

/// Incident id (`M-NNN`, `CAL-NN`, `D-NNN`) with a left boundary, plus
/// identifier shapes (`m452`, `m_452`, `d334`, `cal_12`, case-insensitive)
/// with a left edge of start-or-`_` (D-334 rule 2 over `defined_name`).
fn find_id(line: &str) -> Option<String> {
    for prefix in ["M-", "CAL-", "D-"] {
        let mut rest = line;
        let mut base = 0;
        while let Some(rel) = rest.find(prefix) {
            let i = base + rel;
            let before_is_boundary = match line[..i].chars().next_back() {
                None => true,
                Some(c) => !c.is_alphanumeric(),
            };
            let after = &line[i + prefix.len()..];
            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            if before_is_boundary && !digits.is_empty() {
                return Some(format!("{prefix}{digits}"));
            }
            let advance = rel + prefix.len();
            rest = &rest[advance..];
            base += advance;
        }
    }
    find_identifier_id(line)
}

/// Identifier-shaped incident id: (`m`|`d`|`cal`) + `_`? + digits,
/// case-insensitive, left edge is start-or-`_`, maximal digit run.
/// `m`/`d` need 3+ digits, `cal` needs 2+ (coherent with `CAL-NN`).
fn find_identifier_id(name: &str) -> Option<String> {
    let bytes = name.as_bytes();
    let lower: Vec<u8> = bytes.iter().map(|b| b.to_ascii_lowercase()).collect();
    let mut i = 0;
    while i < lower.len() {
        let (prefix_len, min_digits) = if lower[i..].starts_with(b"cal") {
            (3, 2)
        } else if lower[i] == b'm' || lower[i] == b'd' {
            (1, 3)
        } else {
            i += 1;
            continue;
        };
        let left_ok = i == 0 || bytes[i - 1] == b'_';
        let mut j = i + prefix_len;
        if j < lower.len() && lower[j] == b'_' {
            j += 1;
        }
        let digits_start = j;
        while j < lower.len() && lower[j].is_ascii_digit() {
            j += 1;
        }
        if left_ok && j - digits_start >= min_digits {
            return Some(name[i..j].to_string());
        }
        i += 1;
    }
    None
}

/// Wait or subprocess in the line (specific first: `sleep` would match
/// `Thread::sleep` before quoting it).
fn trigger(line: &str) -> Option<&'static str> {
    [
        "Thread::sleep",
        "thread::sleep",
        "tokio::time::sleep",
        "sleep",
        "Command::new",
        "subprocess",
        "child_process",
        "exec",
    ]
    .into_iter()
    .find(|pattern| has_word(line, pattern))
}

/// New line number of a `@@ -a,b +n,m @@` hunk.
fn hunk_new_line(header: &str) -> Option<u32> {
    let after = header.split('+').nth(1)?;
    after
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .ok()
}

/// Paths of the diff plus added lines with their new line number.
fn parse(diff: &str) -> (Vec<DiffFile>, Vec<AddedLine>) {
    let mut files = Vec::new();
    let mut added = Vec::new();
    let mut current: Option<usize> = None;
    let mut new_line: u32 = 0;
    let mut in_hunk = false;
    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            files.push(DiffFile {
                path: header_path(line),
                is_new: false,
            });
            current = Some(files.len() - 1);
            in_hunk = false;
        } else if line.starts_with("new file mode") || line.starts_with("--- /dev/null") {
            if let Some(i) = current {
                files[i].is_new = true;
            }
        } else if line.starts_with("@@") {
            match hunk_new_line(line) {
                Some(n) => {
                    new_line = n;
                    in_hunk = true;
                }
                None => in_hunk = false,
            }
        } else if line.starts_with('+') && !line.starts_with("+++") {
            if in_hunk {
                if let Some(i) = current {
                    added.push(AddedLine {
                        path: files[i].path.clone(),
                        line: new_line,
                        text: line[1..].to_string(),
                    });
                }
                new_line = new_line.saturating_add(1);
            }
        } else if line.starts_with('\\') {
            // `\ No newline at end of file`: does not advance.
        } else if !line.starts_with('-') {
            // Context (the `---` are already out): advances the new line.
            // A deleted (`-`) line does not move it.
            if in_hunk {
                new_line = new_line.saturating_add(1);
            }
        }
    }
    (files, added)
}

fn build_message(rule: u8, detail: &str, path: &str, line: u32, fix: &str) -> String {
    format!("test-types rule {rule} (D-334): {detail} at {path}:{line}. {fix}")
}

/// Whether the new file `path` declares a test case in its added lines.
/// A shared helper module under `tests/` (Rust `tests/common/mod.rs`,
/// `conftest.py`, a JS fixture file) declares none and is not a new test.
fn declares_case(path: &str, added: &[AddedLine]) -> bool {
    const MARKERS: [&str; 7] = [
        "#[test]",
        "#[tokio::test",
        "def test",
        "class Test",
        "test(",
        "it(",
        "describe(",
    ];
    added.iter().filter(|l| l.path == path).any(|l| {
        let t = l.text.trim_start();
        MARKERS.iter().any(|m| t.starts_with(m))
    })
}

/// The three D-334 rejections over `diff` (unified) and `changed`.
///
/// `changed` holds the paths touched by the delivery; the rule-1
/// non-test pair is looked up in the union of the diff and that list.
/// It never reads the tree.
#[must_use]
pub fn check(diff: &str, changed: &[String]) -> Vec<Rejection> {
    let (files, added) = parse(diff);
    let mut touched: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    for path in changed {
        touched.push(path.as_str());
    }
    let mut out = Vec::new();
    for file in &files {
        if file.is_new
            && is_test_path(&file.path)
            && declares_case(&file.path, &added)
            && !touched.iter().any(|t| *t != file.path && !is_test_path(t))
        {
            out.push(Rejection {
                rule: 1,
                path: file.path.clone(),
                line: 1,
                message: build_message(
                    1,
                    "new test without a paired module",
                    &file.path,
                    1,
                    "Add the case to the existing contract test instead of creating a new file.",
                ),
            });
        }
    }
    for line in &added {
        if !is_source_extension(&line.path) {
            continue;
        }
        if is_test_path(&line.path) {
            if let Some(name) = defined_name(&line.text) {
                if let Some(id) = find_id(&name) {
                    out.push(Rejection {
                        rule: 2,
                        path: line.path.clone(),
                        line: line.line,
                        message: build_message(
                            2,
                            &format!("name with incident id ({id})"),
                            &line.path,
                            line.line,
                            "Rename without the id and put the M-NNN in the commit.",
                        ),
                    });
                }
            }
        }
        if is_unitary_path(&line.path) {
            if let Some(token) = trigger(&line.text) {
                out.push(Rejection {
                    rule: 3,
                    path: line.path.clone(),
                    line: line.line,
                    message: build_message(
                        3,
                        &format!("`{token}` in unitary test"),
                        &line.path,
                        line.line,
                        "Remove the wait or the subprocess, or move the test out of the unitary path.",
                    ),
                });
            }
        }
    }
    out
}
