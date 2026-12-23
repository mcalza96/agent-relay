//! Architecture ratchet (FUENTE-UNICA-S6): the three retired files have
//! exactly one production door left.
//!
//! What is scanned: every `crates/*/src/**/*.rs` outside `crates/relay-log/`,
//! production code only (line/block comments stripped, `#[cfg(test)]` items
//! skipped — test fixtures may stage legacy files freely). A file "hits"
//! when its production code mentions one of the retired filenames
//! (`aprobaciones.jsonl`, `registro.jsonl`) or the retired launch log
//! (`.lanzar/log` literals and `join("log")` reads).
//!
//! The S6 cut removed the three writers (`aprobar` no longer appends
//! signatures, `registrar` no longer appends the log nor rewrites the
//! registry, `archivar_cola` no longer moves log lines) and routed every
//! production reader through the union doors in `relay-log::consultas`
//! (`lanzamientos_todos`, `firmas_todas`, `sesiones_todas`: table row first,
//! frozen file filling the gaps). A new production mention outside
//! `relay-log` is either a reappearing reader/writer or a stale pointer, so
//! this test is exact-equality like `arch_receipts.rs`: a new hit fails, and
//! a drained allowlist entry fails too, so the list only shrinks.

const PATTERNS: [&str; 4] = [
    "aprobaciones.jsonl",
    "registro.jsonl",
    ".lanzar/log",
    "join(\"log\")",
];

/// Files with production-code hits today: none.
const ALLOWLIST: &[&str] = &[];

#[test]
fn no_new_retired_file_io_outside_relay_log() {
    super::comun::ratchet(
        &PATTERNS,
        true,
        ALLOWLIST,
        "retired-file mentions outside relay-log",
        "a reader/writer reappeared — route it through the relay_log::consultas union doors instead of adding it here",
    );
}
