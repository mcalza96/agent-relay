//! Orders queued behind their predecessors (DEPENDIENTE-SE-LANZA-SOLO): the
//! wait is resolved every pass by the launch check, and a discarded
//! predecessor asks the supervisor once.

/// Queue-entry field: the discarded predecessor set already noticed, so one
/// wait asks the supervisor once even after the mailbox row is read.
pub const NOTICED: &str = "wait_notice";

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
    use super::decision_text;

    /// The notice names the order, the ticket and every discarded
    /// predecessor, and reads as a decision.
    #[test]
    fn a_discarded_predecessor_is_named_per_order() {
        let text = decision_text("T-9", "T-9--1", &["B".to_string()]);
        assert!(text.starts_with("[decisión]"), "{text}");
        assert!(text.contains("T-9"), "{text}");
        assert!(text.contains('B'), "{text}");
    }
}
