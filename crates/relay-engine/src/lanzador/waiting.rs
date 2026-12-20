//! Orders queued behind their predecessors (DEPENDIENTE-SE-LANZA-SOLO): a
//! wait that releases itself. A closed predecessor releases the order; a
//! discarded one keeps it queued and asks the supervisor once.

use crate::lanzables::Outcome;

/// Queue-entry field: the discarded predecessor set already noticed, so one
/// wait asks the supervisor once even after the mailbox row is read.
pub const NOTICED: &str = "wait_notice";

/// What one waiting order does this tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wait {
    /// Nothing recorded, or every predecessor closed: launch normally.
    Free,
    /// Still waiting on an open predecessor: skip silently.
    Waiting,
    /// A predecessor was discarded: keep queued and notice these.
    Discarded(Vec<String>),
}

/// The decision over the recorded predecessors and their present state.
pub fn decide(predecessors: &[String], outcome: impl Fn(&str) -> Outcome) -> Wait {
    let mut discarded = Vec::new();
    let mut open = false;
    for p in predecessors {
        match outcome(p) {
            Outcome::Closed => {}
            Outcome::Discarded => discarded.push(p.clone()),
            Outcome::Open => open = true,
        }
    }
    if !discarded.is_empty() {
        Wait::Discarded(discarded)
    } else if open {
        Wait::Waiting
    } else {
        Wait::Free
    }
}

/// The `[decisión]` for a waiting order whose predecessor was discarded.
#[must_use]
pub fn decision_text(ticket: &str, pedido: &str, discarded: &[String]) -> String {
    format!(
        "[decisión] {ticket} sigue en cola esperando a {}, que se descartó (pedido {pedido}): \
         decide si lo lanzas o lo retiras.",
        discarded.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::{decide, decision_text, Wait};
    use crate::lanzables::Outcome;

    fn outcome_of<'a>(
        open: &'a [&'a str],
        discarded: &'a [&'a str],
    ) -> impl Fn(&str) -> Outcome + 'a {
        move |t| {
            if discarded.contains(&t) {
                Outcome::Discarded
            } else if open.contains(&t) {
                Outcome::Open
            } else {
                Outcome::Closed
            }
        }
    }

    #[test]
    fn an_open_predecessor_waits_and_a_closed_one_releases() {
        let one = vec!["A".to_string()];
        assert_eq!(decide(&one, outcome_of(&["A"], &[])), Wait::Waiting);
        assert_eq!(decide(&one, outcome_of(&[], &[])), Wait::Free);
    }

    #[test]
    fn a_discarded_predecessor_is_named_per_order() {
        let two = vec!["A".to_string(), "B".to_string()];
        assert_eq!(
            decide(&two, outcome_of(&["A"], &["B"])),
            Wait::Discarded(vec!["B".to_string()])
        );
        let text = decision_text("T-9", "T-9--1", &["B".to_string()]);
        assert!(text.starts_with("[decisión]"), "{text}");
        assert!(text.contains("T-9"), "{text}");
        assert!(text.contains('B'), "{text}");
    }
}
