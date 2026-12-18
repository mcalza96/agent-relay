//! Architecture ratchet (FUENTE-UNICA-S3, plan step 5): no mailbox-view file
//! IO may (re)appear outside the two doors in `relay-notify`.
//!
//! Scanned: every `crates/*/src/**/*.rs`, production code only (comments
//! stripped, `#[cfg(test)]` items skipped — test fixtures may stage legacy
//! files freely). A file hits when its production code builds a mailbox-view
//! path: since the cut, message rows are `mensaje.*` facts in `eventos.db`
//! and the `.md` files are generated views. The hit set must equal the
//! allowlist EXACTLY:
//!
//! - `relay-notify/src/semilla.rs` — the one-time legacy importer (the only
//!   production code that parses a pre-cut `<buzon>.md` and its `archivo/`
//!   rows).
//! - `relay-notify/src/mailbox.rs` — the single writer: it owns the live
//!   view path (`<buzon>.md`) and appends the monthly archive views. Rows
//!   still come from the events; the files are never read for rows.

/// Mailbox-view path shapes: the dead `.md.seq` sidecar, the legacy live
/// path, the live view path and the monthly archive view path.
const PATTERNS: [&str; 4] = [".md.seq", "{buzon}.md", "\"{}.md\"", "-{mes}.md"];

const ALLOWLIST: &[&str] = &[
    "crates/relay-notify/src/mailbox.rs",
    "crates/relay-notify/src/semilla.rs",
];

#[test]
fn no_mailbox_view_file_io_outside_the_doors() {
    super::comun::ratchet(
        &PATTERNS,
        false,
        ALLOWLIST,
        "mailbox-view file hits",
        "route mailbox rows through relay-notify Mailbox / relay_log::buzon",
    );
}
