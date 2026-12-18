//! Fail-closed guard for the single integration-test binary.
//!
//! `crates/relay-gate/Cargo.toml` sets `autotests = false` with one
//! explicit `[[test]]` target, so a stray `tests/*.rs` (or a `tests/it/*.rs`
//! without its `mod` line in `main.rs`) would silently neither compile nor
//! run while the gate stays green. This test fails on either drift; fix it by
//! running (from the repo root):
//! `sh crates/relay-cli/tests/consolidate.sh relay-gate`.
//!
//! Exception (owner 2026-12-10, M-1650): `humo_entradas.rs` stays a
//! standalone binary because the delivery gate reads its command from main,
//! not from the tree under test — a PR cannot change its own gate.

#[test]
fn single_binary_layout_stays_closed() {
    let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    relay_core::testkit::layout::single_binary(
        &tests,
        &["humo_entradas.rs"],
        "sh crates/relay-cli/tests/consolidate.sh relay-gate",
    )
    .unwrap_or_else(|e| panic!("{e}"));
}
