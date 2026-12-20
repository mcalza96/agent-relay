//! Architecture ratchet (FUENTE-UNICA-S8, plan step 8; line mode retired):
//! no production code names the retired `.lineas` directory.
//!
//! Scanned: every `crates/*/src/**/*.rs`, production code only (`//` and
//! `/* */` comments stripped, `#[cfg(test)]` items skipped).

/// (retired literal, files allowed to name it in production code).
const PATTERNS: &[(&str, &[&str])] = &[("\".lineas\"", &[])];

#[test]
fn no_production_writer_touches_the_retired_line_files() {
    super::comun::literals(PATTERNS);
}
