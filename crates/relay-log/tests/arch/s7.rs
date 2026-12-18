//! Architecture ratchet (FUENTE-UNICA-S7, plan step 7): no production code
//! outside the single-store migration touches the retired notice files.
//!
//! Scanned: every `crates/*/src/**/*.rs`, production code only (`//` and
//! `/* */` comments stripped, `#[cfg(test)]` items skipped — tests stage
//! legacy files freely). A file hits a pattern when its production code
//! names the retired literal:
//!
//! - `.avisos.db` (the per-mailbox outbox): only the one-time importer in
//!   `relay-log` names it.
//! - `.aviso-dev` (the finished-dev marks): only the table migration in
//!   `relay-log` names it.
//! - `estado-avisos` (the consultable constancy): only the table migration
//!   in `relay-log` names it.
//! - `.aviso-pendiente`, `.md.seq` (retired with no migration): no file
//!   names them at all.
//!
//! Every pattern hit set must equal its allowlist EXACTLY.

/// (retired literal, files allowed to name it in production code).
const PATTERNS: &[(&str, &[&str])] = &[
    (".avisos.db", &["crates/relay-log/src/buzon.rs"]),
    (".aviso-dev", &["crates/relay-log/src/notice.rs"]),
    ("estado-avisos", &["crates/relay-log/src/notice.rs"]),
    (".aviso-pendiente", &[]),
    (".md.seq", &[]),
];

#[test]
fn no_production_writer_touches_the_retired_notice_stores() {
    super::comun::literals(PATTERNS);
}
