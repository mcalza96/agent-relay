//! Fail-closed guard for the single integration-test binary.
//!
//! `crates/relay-cli/Cargo.toml` sets `autotests = false` with one
//! explicit `[[test]]` target, so a stray `tests/*.rs` (or a `tests/it/*.rs`
//! without its `mod` line in `main.rs`) would silently neither compile nor
//! run while the gate stays green. This test fails on either drift; fix it by
//! running (from the repo root):
//! `sh crates/relay-cli/tests/consolidate.sh relay-cli`.

#[test]
fn single_binary_layout_stays_closed() {
    let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    relay_core::testkit::layout::single_binary(
        &tests,
        &[],
        "sh crates/relay-cli/tests/consolidate.sh relay-cli",
    )
    .unwrap_or_else(|e| panic!("{e}"));
}
