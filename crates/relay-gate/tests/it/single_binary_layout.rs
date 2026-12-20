//! Fail-closed guard for the single integration-test binary.
//!
//! `crates/relay-gate/Cargo.toml` sets `autotests = false` with one
//! explicit `[[test]]` target, so a stray `tests/*.rs` (or a `tests/it/*.rs`
//! without its `mod` line in `main.rs`) would silently neither compile nor
//! run while the gate stays green. This test fails on either drift; fix it by
//! running (from the repo root):
//! `sh scripts/consolidate-tests.sh relay-gate`.
//!
//! `humo_entradas` joined the binary in TESTS-UN-BINARIO-POR-CRATE: the
//! M-1650 exception (the delivery gate read its command from main) ended when
//! the gate started reading `tests_arbol` from the judged tree (#1939).

#[test]
fn single_binary_layout_stays_closed() {
    let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    relay_core::testkit::layout::single_binary(
        &tests,
        &[],
        "sh scripts/consolidate-tests.sh relay-gate",
    )
    .unwrap_or_else(|e| panic!("{e}"));
}
