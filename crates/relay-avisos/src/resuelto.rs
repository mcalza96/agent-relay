//! A reminder whose fact already resolved is never sent (RUST-31).
//!
//! Evidence comes from injected provider outputs (PR state, ancestor
//! check, ticket state), so this module stays pure: the `notice` handler
//! reads the network and the disk.

/// Evidence that the fact already resolved, or `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidencia(pub String);

/// Ticket evidence from the STATUS row state.
#[must_use]
pub fn evidencia_ticket(ticket: &str, estado: &str) -> Option<Evidencia> {
    match estado {
        "closed" | "dropped" => Some(Evidencia(format!("ticket {ticket} {estado}"))),
        _ => None,
    }
}
