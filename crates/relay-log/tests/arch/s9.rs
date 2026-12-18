//! Architecture ratchet (FUENTE-UNICA-S9): the residual rewritten state
//! files under `.sesiones/` (the away window, the macOS sleep cache and
//! the token-sample baseline) live in the `estado_residual` table of
//! `eventos.db` through `relay_log::estado`; no production writer touches
//! those files any more.
//!
//! Scanned: every `crates/*/src/**/*.rs`, production code only (`//` and
//! `/* */` comments stripped, `#[cfg(test)]` items skipped — tests stage
//! legacy files freely). Literals and their exact allowlists:
//!
//! - `".sesiones` (a quoted path opening): the directory itself may still be named only by the
//!   lock/queue/evidence infrastructure (the gate queue and its lock, the
//!   daemon motor state, the merge lock, gate run logs and the raw
//!   per-test durations, the append-only telemetry ledgers), by the
//!   frozen legacy readers (`relay-log` import/consultas and the away
//!   fallback), by the archivers/watchers of the raw
//!   logs. Any new production writer of the directory fails here.
//! - `"away.json"`: only `relay-cli/away.rs` (the frozen fallback path).
//! - `"tokens-muestras.json"`: only `relay-cli/despertar_tokens.rs`
//!   (the frozen fallback path).
//! - `"reposo.json"` and `"main-rojo-avisado"`: nobody — the sleep cache
//!   is a row now and the main-red sentinel is dead.

/// (literal, files allowed to name it in production code).
const PATTERNS: &[(&str, &[&str])] = &[
    (
        "\".sesiones",
        &[
            "crates/relay-board/src/archivar.rs",
            "crates/relay-cli/src/cmd/away.rs",
            "crates/relay-cli/src/cmd/costo_fondo.rs",
            "crates/relay-cli/src/cmd/despertar_tokens.rs",
            "crates/relay-cli/src/cmd/panel_live.rs",
            "crates/relay-cli/src/cmd/verificar.rs",
            "crates/relay-config/src/rutas.rs",
            "crates/relay-engine/src/daemon.rs",
            "crates/relay-engine/src/merge_cadena.rs",
            "crates/relay-engine/src/merge_encolar.rs",
            "crates/relay-engine/src/recursos.rs",
            "crates/relay-gate/src/cola_io.rs",
            "crates/relay-gate/src/delivery.rs",
            "crates/relay-log/src/consultas.rs",
            "crates/relay-log/src/importar.rs",
            "crates/relay-log/src/notice.rs",
            "crates/relay-notify/src/sin_registro.rs",
            "crates/relay-observe/src/observar/mod.rs",
        ],
    ),
    ("\"away.json\"", &["crates/relay-cli/src/cmd/away.rs"]),
    (
        "\"tokens-muestras.json\"",
        &["crates/relay-cli/src/cmd/despertar_tokens.rs"],
    ),
    ("\"reposo.json\"", &[]),
    ("\"main-rojo-avisado\"", &[]),
];

#[test]
fn no_production_writer_touches_the_retired_residual_state_files() {
    super::comun::literals(PATTERNS);
}
