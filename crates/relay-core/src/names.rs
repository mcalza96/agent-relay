//! Single name and board-state primitives (epic net-reduce).
//!
//! One rule per concept. The four `nombre_valido` copies were two concepts:
//! adapter directory names (with two divergent rules) and path-safe segment
//! names (the same rule written twice). The two `estado_de`/`CONOCIDOS`
//! copies agreed on the seven states but differed in order and in the tail
//! check. Every caller imports from here now.

/// Adapter directory name (`adapters/<name>`).
///
/// Keeps the discovery rule (lowercase, digits, `_`, `-`): the launch gate
/// was stricter than the discovery it guards (no `_`, lowercase start), so
/// an installed `a_b` adapter listed but never launched. Widening the gate
/// is safe: the charset stays traversal-free (no `.`, `/`, or uppercase),
/// and a name still needs its `adapter.toml` on disk to take effect.
/// `a_b` is valid; `PM-x` is not (uppercase was rejected by both rules).
#[must_use]
pub fn adapter_name_valid(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// Path-safe segment name (mailbox, line): `^[A-Za-z0-9][A-Za-z0-9._-]*$`.
#[must_use]
pub fn path_safe_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Board states, longest first.
pub const BOARD_STATES: [&str; 7] = [
    "in progress",
    "reported",
    "deferred",
    "returned",
    "pending",
    "dropped",
    "closed",
];

/// The state a cell opens with (`closed (auto: ...)` reads `closed`), or
/// `None` (`closedx` stays unknown: a trailing word char extends the token).
///
/// Keeps the board tail check (Unicode alphanumeric): a trailing non-ASCII
/// letter still extends the token instead of matching the bare state.
#[must_use]
pub fn board_state_of(cell: &str) -> Option<&'static str> {
    let text = cell.trim().trim_matches('*').trim();
    BOARD_STATES.iter().find_map(|state| {
        text.strip_prefix(state).filter(|tail| {
            tail.chars()
                .next()
                .is_none_or(|c| c != '_' && !c.is_alphanumeric() && c != '-')
        })?;
        Some(*state)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_rule_allows_underscore_rejects_uppercase() {
        assert!(adapter_name_valid("a_b"));
        assert!(adapter_name_valid("opencode"));
        assert!(!adapter_name_valid("PM-x"));
        assert!(!adapter_name_valid(""));
    }

    #[test]
    fn path_rule_rejects_dot_segments() {
        assert!(path_safe_name("PO"));
        assert!(path_safe_name("R.1_x-2"));
        assert!(!path_safe_name("../x"));
        assert!(!path_safe_name(".x"));
    }

    #[test]
    fn board_cell_reads_state_prefix_only() {
        assert_eq!(board_state_of("closed (auto: pedido vivo)"), Some("closed"));
        assert_eq!(board_state_of("closedx"), None);
    }
}
