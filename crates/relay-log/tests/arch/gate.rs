//! Architecture ratchet (FUENTE-UNICA-S5, plan step 5): no gate-book file
//! IO may (re)appear outside `relay-log`.
//!
//! Scanned: every `crates/*/src/**/*.rs` outside `crates/relay-log`,
//! production code only (comments stripped, `#[cfg(test)]` items skipped —
//! test fixtures may stage legacy files freely). A file hits when its
//! production code mentions `gates.jsonl` or `gates-archivo.jsonl`: since
//! the cut, gate results are `gate.finished` events in `eventos.db` and the
//! only doors are `relay_log::gate` (write) and `relay_log::consultas::
//! gate_rows*` (read). The hit set must equal the allowlist EXACTLY.
//!
//! Allowlist (one entry, data not IO): `relay-dist/src/presets.rs` — the
//! HUMO smoke-evidence strings cite real historical runs (path + sha +
//! test counts) as evidence text; nothing opens them.

const PATTERNS: [&str; 2] = ["gates.jsonl", "gates-archivo.jsonl"];

const ALLOWLIST: &[&str] = &["crates/relay-dist/src/presets.rs"];

#[test]
fn no_gate_book_file_io_outside_relay_log() {
    super::comun::ratchet(
        &PATTERNS,
        true,
        ALLOWLIST,
        "gate-book file hits outside relay-log",
        "route gate results through relay_log::gate / gate_rows",
    );
}
