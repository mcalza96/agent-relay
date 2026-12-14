//! Bounded reads: the nucleus rule every harness pre-tool hook enforces.
//!
//! A read of a file longer than `max_lines` without a range is rejected with
//! an actionable hint (search first, then read the range); rereading the same
//! range of a file the session already read, unmodified since, is rejected as
//! already in context. The decision is pure: the caller (a harness hook via
//! `relay lectura decidir`) supplies the file facts and the session ledger,
//! so the rule is identical in every harness.
//!
//! [`filter_test_output`] keeps the same contract for test runs: the full
//! log stays in a file, only failures and the summary line come back. Its
//! markers are the ones `references/test-speed.md` ("Run once, then filter")
//! already uses, so shell recipes and this function agree.

/// Default cap: a read without `offset`/`limit` over a file longer than
/// this is rejected. The project config (`[lectura] max_sin_rango`) may set
/// another value; the hooks pass it in, this default never changes silently.
pub const MAX_LINES_WITHOUT_RANGE: u64 = 300;

/// Rule id of a rejected unranged read, as logged in `.bloqueos.log`.
pub const RULE_UNRANGED_READ: &str = "lectura-acotada";

/// Rule id of a rejected reread, as logged in `.bloqueos.log`.
pub const RULE_REREAD: &str = "lectura-repetida";

/// Actionable hint for a rejected unranged read (wording from the ticket).
pub const HINT_UNRANGED_READ: &str = "usa grep -n / mcview / codegraph y lee con offset+limit";

/// Actionable hint for a rejected reread (wording from the ticket).
pub const HINT_REREAD: &str = "ya está en tu contexto";

/// What the session read last for one path: the requested range plus the
/// file identity at that time. The hook stores one per path per session;
/// an edit changes mtime/size, so a post-edit reread passes by construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReadFingerprint {
    /// Requested first line (`None` = whole file from the top).
    pub offset: Option<u64>,
    /// Requested line count (`None` = to the end of the file).
    pub limit: Option<u64>,
    /// File mtime at read time, millis since the epoch.
    pub mtime_ms: u64,
    /// File size at read time, in bytes.
    pub size: u64,
}

/// The nucleus verdict for one read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadDecision {
    /// The read may proceed; the caller records its fingerprint.
    Allow,
    /// Whole-file read of a file longer than the cap: search, then range.
    RejectUnranged,
    /// Same range, file untouched since the session's last read.
    RejectReread,
}

/// Decide one read (pure: no IO, no clock).
///
/// * `file_lines`: line count of the file being read.
/// * `has_range`: the read carries `offset` and/or `limit`.
/// * `max_lines`: project cap (`[lectura] max_sin_rango`, else
///   [`MAX_LINES_WITHOUT_RANGE`]).
/// * `prior`: the session's last fingerprint for this path, if any.
/// * `current`: the fingerprint of the read being decided.
#[must_use]
pub fn decide_read(
    file_lines: u64,
    has_range: bool,
    max_lines: u64,
    prior: Option<&ReadFingerprint>,
    current: &ReadFingerprint,
) -> ReadDecision {
    if !has_range && file_lines > max_lines.max(1) {
        return ReadDecision::RejectUnranged;
    }
    if let Some(prev) = prior {
        let same_range = prev.offset == current.offset && prev.limit == current.limit;
        let untouched = prev.mtime_ms == current.mtime_ms && prev.size == current.size;
        if same_range && untouched {
            return ReadDecision::RejectReread;
        }
    }
    ReadDecision::Allow
}

/// The `bloqueado:` line the hook throws for a rejection, or `None` on
/// allow. Single source of the verdict text: hooks forward it verbatim.
#[must_use]
pub fn describe_rejection(decision: ReadDecision, path: &str, file_lines: u64) -> Option<String> {
    match decision {
        ReadDecision::Allow => None,
        ReadDecision::RejectUnranged => Some(format!(
            "bloqueado: {RULE_UNRANGED_READ} ({path} tiene {file_lines} líneas y se pidió sin rango). \
             {HINT_UNRANGED_READ}."
        )),
        ReadDecision::RejectReread => Some(format!(
            "bloqueado: {RULE_REREAD} ({path} sin cambios desde tu última lectura). {HINT_REREAD}."
        )),
    }
}

/// Shrink a test log to failures plus the summary line.
///
/// The full output stays in a file; only these lines come back: cargo
/// summaries (`test result: ...`), failed tests (`... FAILED`, `failures:`,
/// `FAILED ...`), panics with their location (`panicked at ...`), and
/// compile errors (`error...`, `error[...]`). Continuation lines of a
/// `failures:` list are kept; everything else (passing tests, progress,
/// build chatter) is dropped. An all-green log returns just its summary
/// lines.
#[must_use]
pub fn filter_test_output(output: &str) -> String {
    let mut kept = Vec::new();
    let mut in_failures = false;
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed == "failures:" {
            in_failures = true;
            kept.push(line);
            continue;
        }
        if in_failures {
            if trimmed.is_empty() || trimmed.starts_with("test result") {
                in_failures = false;
            } else {
                kept.push(line);
                continue;
            }
        }
        if trimmed.contains("test result:")
            || trimmed.contains("FAILED")
            || trimmed.contains("panicked at")
            || trimmed.starts_with("error")
            || trimmed.starts_with("error[")
        {
            kept.push(line);
        }
    }
    let mut out = kept.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn fingerprint(offset: Option<u64>, limit: Option<u64>) -> ReadFingerprint {
        ReadFingerprint {
            offset,
            limit,
            mtime_ms: 7,
            size: 11,
        }
    }

    #[test]
    fn whole_file_read_over_the_cap_is_rejected() {
        let current = fingerprint(None, None);
        let decision = decide_read(301, false, MAX_LINES_WITHOUT_RANGE, None, &current);
        assert_eq!(decision, ReadDecision::RejectUnranged);
        let message = describe_rejection(decision, "src/big.rs", 301).expect("message");
        assert!(message.contains(HINT_UNRANGED_READ), "{message}");
    }

    #[test]
    fn whole_file_read_at_the_cap_passes() {
        let current = fingerprint(None, None);
        let decision = decide_read(300, false, MAX_LINES_WITHOUT_RANGE, None, &current);
        assert_eq!(decision, ReadDecision::Allow);
        assert_eq!(describe_rejection(decision, "src/small.rs", 300), None);
    }

    #[test]
    fn ranged_read_passes() {
        let current = fingerprint(Some(900), Some(40));
        let decision = decide_read(5000, true, MAX_LINES_WITHOUT_RANGE, None, &current);
        assert_eq!(decision, ReadDecision::Allow);
    }

    #[test]
    fn reread_of_an_untouched_file_is_rejected() {
        let prior = fingerprint(Some(0), Some(50));
        let current = fingerprint(Some(0), Some(50));
        let decision = decide_read(5000, true, MAX_LINES_WITHOUT_RANGE, Some(&prior), &current);
        assert_eq!(decision, ReadDecision::RejectReread);
        let message = describe_rejection(decision, "src/big.rs", 5000).expect("message");
        assert!(message.contains(HINT_REREAD), "{message}");
    }

    #[test]
    fn reread_after_an_edit_passes() {
        let prior = fingerprint(Some(0), Some(50));
        let current = ReadFingerprint {
            mtime_ms: 8,
            size: 13,
            ..fingerprint(Some(0), Some(50))
        };
        let decision = decide_read(5000, true, MAX_LINES_WITHOUT_RANGE, Some(&prior), &current);
        assert_eq!(decision, ReadDecision::Allow);
    }

    #[test]
    fn new_range_over_the_same_file_passes() {
        let prior = fingerprint(Some(0), Some(50));
        let current = fingerprint(Some(50), Some(50));
        let decision = decide_read(5000, true, MAX_LINES_WITHOUT_RANGE, Some(&prior), &current);
        assert_eq!(decision, ReadDecision::Allow);
    }

    #[test]
    fn filter_keeps_only_the_failure_and_the_summary() {
        let log = "\
running 3 tests
test ok_one ... ok
test broken ... FAILED
test ok_two ... ok
failures:
    broken
test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured
";
        let filtered = filter_test_output(log);
        assert!(filtered.contains("test broken ... FAILED"), "{filtered}");
        assert!(filtered.contains("test result: FAILED"), "{filtered}");
        assert!(!filtered.contains("ok_one"), "{filtered}");
        assert!(!filtered.contains("running 3 tests"), "{filtered}");
    }

    #[test]
    fn filter_keeps_panics_with_location_and_drops_passes() {
        let log = "\
test green ... ok
thread 'worker' panicked at src/queue.rs:12:3:
queue overflow
test result: ok. 1 passed; 0 failed
";
        let filtered = filter_test_output(log);
        assert!(
            filtered.contains("panicked at src/queue.rs:12:3:"),
            "{filtered}"
        );
        assert!(filtered.contains("test result: ok"), "{filtered}");
        assert!(!filtered.contains("test green"), "{filtered}");
    }
}
