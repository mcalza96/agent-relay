//! Fail-closed guard for the single integration-test binary.
//!
//! `crates/relay-engine/Cargo.toml` sets `autotests = false` with one
//! explicit `[[test]]` target, so a stray `tests/*.rs` (or a `tests/it/*.rs`
//! without its `mod` line in `main.rs`) would silently neither compile nor
//! run while the gate stays green. This test fails on either drift; fix it by
//! running (from the repo root):
//! `sh scripts/consolidate-tests.sh relay-engine`.

#[test]
fn single_binary_layout_stays_closed() {
    let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    relay_core::testkit::layout::single_binary(
        &tests,
        &[],
        "sh scripts/consolidate-tests.sh relay-engine",
    )
    .unwrap_or_else(|e| panic!("{e}"));
}
