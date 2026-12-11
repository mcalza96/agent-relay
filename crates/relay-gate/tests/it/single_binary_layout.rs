//! Fail-closed guard for the single integration-test binary.
//!
//! `crates/relay-gate/Cargo.toml` sets `autotests = false` with one
//! explicit `[[test]]` target, so a stray `tests/*.rs` (or a `tests/it/*.rs`
//! without its `mod` line in `main.rs`) would silently neither compile nor
//! run while the gate stays green. This test fails on either drift; fix it by
//! running (from the repo root):
//! `sh crates/relay-cli/tests/consolidate.sh relay-gate`.

use std::collections::BTreeSet;
use std::fs;

const FIX_HINT: &str = "sh crates/relay-cli/tests/consolidate.sh relay-gate";

fn read_dir_sorted(dir: &std::path::Path) -> Vec<String> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) => panic!("cannot list {}: {err}", dir.display()),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => panic!("cannot read entry in {}: {err}", dir.display()),
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        names.push(name);
    }
    names.sort();
    names
}

fn parse_mod_stems(main_rs: &str) -> BTreeSet<String> {
    let mut stems = BTreeSet::new();
    for line in main_rs.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("mod ") else {
            continue;
        };
        let Some(rest) = rest.strip_suffix(';') else {
            continue;
        };
        stems.insert(rest.trim().to_owned());
    }
    stems
}

#[test]
fn single_binary_layout_stays_closed() {
    let tests_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests");
    let it_dir = tests_dir.join("it");

    // (a) No stray test file may sit at the tests/ root, except the
    // delivery-smoke binary (see below): with `autotests = false` cargo
    // would never build any other stray.
    // Exception (owner 2026-12-10, M-1650): `humo_entradas.rs` stays a
    // standalone binary because the delivery gate reads its command from
    // main, not from the tree under test — a PR cannot change its own
    // gate. relay-gate = `it` + `humo_entradas`.
    let mut strays = Vec::new();
    for name in read_dir_sorted(&tests_dir) {
        if name.ends_with(".rs") && name != "humo_entradas.rs" {
            strays.push(name);
        }
    }
    assert!(
        strays.is_empty(),
        "stray test file(s) at crates/relay-gate/tests/: {strays:?}; \
         they are NOT built (autotests = false). Except humo_entradas.rs (M-1650 \
         delivery-smoke standalone binary), for each stray: move it to tests/it/ and add mod <stem>; to tests/it/main.rs \
         (or run {FIX_HINT} to do both)."
    );

    // (b) Every tests/it/*.rs file must have its `mod` line in main.rs,
    // and every `mod` line must point at an existing file.
    let mut file_stems = BTreeSet::new();
    for name in read_dir_sorted(&it_dir) {
        if name.ends_with(".rs") && name != "main.rs" {
            file_stems.insert(name.trim_end_matches(".rs").to_owned());
        }
    }
    let main_path = it_dir.join("main.rs");
    let main_rs = match fs::read_to_string(&main_path) {
        Ok(contents) => contents,
        Err(err) => panic!("cannot read {}: {err}", main_path.display()),
    };
    let mod_stems = parse_mod_stems(&main_rs);

    let missing_mod: Vec<&String> = file_stems.difference(&mod_stems).collect();
    let missing_file: Vec<&String> = mod_stems.difference(&file_stems).collect();
    assert!(
        missing_mod.is_empty() && missing_file.is_empty(),
        "tests/it/ layout drift: file(s) without `mod` line: {missing_mod:?}, \
         `mod` line(s) without file: {missing_file:?}; regenerate with: {FIX_HINT}"
    );
}
