//! Bounded reads: the nucleus rule every harness pre-tool hook enforces.
//!
//! A read of a file longer than `max_lines` without a range is rejected
//! with an actionable hint (search first, then read the range); rereading
//! the same range of a file the session already read, unmodified since, is
//! rejected as already in context. The decision is pure: the caller (a
//! harness hook via `relay lectura decidir`) supplies the file facts and
//! the session ledger, so the rule is identical in every harness.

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
}
