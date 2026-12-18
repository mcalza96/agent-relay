//! Owner routing: the `[al-dueño]` mark (RUST-31).
//!
//! Pure predicates only: mailbox scans, clocks and sends live in the
//! `notice` bridge handler. Wire strings stay Spanish for parity with the
//! mailbox rows the Python bridge still reads.

/// Case-insensitive `[al-dueño]` mark.
#[must_use]
pub fn es_al_dueno(texto: &str) -> bool {
    let lower = texto.to_lowercase().replace('ñ', "n");
    lower.contains("[al-dueno]")
}
