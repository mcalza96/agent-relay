//! Architecture ratchet (FUENTE-UNICA-R4, plan step 1): no receipt/queue
//! reader may (re)appear outside `relay-log`.
//!
//! What is scanned: every `crates/*/src/**/*.rs` outside `crates/relay-log/`,
//! production code only (line/block comments stripped, `#[cfg(test)]` items
//! skipped — test fixtures may stage legacy files freely). A file "hits"
//! when its production code mentions a receipt/queue suffix literal
//! (`.delivery`, `.json.claim`, `.json.blocked`, `.json.discarded`) or one
//! of the legacy reader symbols (`recibos_con_ruta`, `leer_cola`,
//! `recibo_escritor::leer_recibo`, `ruta_recibo`).
//!
//! The ticket's literal criterion is zero hits with ONE documented
//! exception (below). That zero is not reachable yet without deleting
//! surface the approved plan and R1/R2/R3/R5/R6 deliberately kept, so this
//! test is a ratchet instead: the hit set must equal the allowlist below
//! EXACTLY. A new hit (a reappearing reader) fails; a drained entry
//! (a hit that went away) also fails, so the list only shrinks. The
//! temporary-revert proof in the R4 report shows both directions bite.
//!
//! Allowlist groups (every entry is a known keep, not a new reader):
//!
//! 1. THE documented exception: `panel_live.rs` — the mtime watcher
//!    signature (a file *name* changing tells the panel to redraw; it
//!    never reads receipt state). `reglas/stuck.rs` sits in the same group: its
//!    `.delivery` path is read for mtime only (the clock preference),
//!    never for content.
//! 2. Suffix vocabulary and DB-suffix comparisons: `relay-core::legacy`
//!    is the single status/suffix translation table; engine launcher
//!    files compare the suffix *column* relay-log already resolved
//!    (`.json.claim` etc. as data values, not file walks).
//! 3. Writer path construction: `reserva`, `registrar`, `motor_real`,
//!    `avanzar`, `recibo_escritor::ruta_recibo` build the `_ruta` string
//!    the projector reads its suffix from. Since the R4 write cut no file
//!    lands there; the string only carries the stage.
//! 4. Homonyms and labels, not readers: `turn_end::leer_cola` (the hook
//!    transcript queue, explicitly excluded by the plan), `gate_ejecutar`
//!    (`..delivery::` module paths match `.delivery`), `medidas`
//!    (descriptive source labels naming `.delivery` inputs).
//!
//! FUENTE-UNICA-S2 item 4c drained the former groups 2 (delegating
//! wrappers and their callers) and 5 (legacy file readers): every
//! receipt/queue enumeration now answers from `relay_log` root readers
//! (`receipt_at`, `receipts_with_path_at`, `queue_at`,
//! `terminal_ids_at`, `discarded_queue_at`) and the S2 drained list is
//! exactly those groups' files.

const PATTERNS: [&str; 8] = [
    ".delivery",
    ".json.claim",
    ".json.blocked",
    ".json.discarded",
    "recibos_con_ruta",
    "leer_cola",
    "recibo_escritor::leer_recibo",
    "ruta_recibo",
];

/// Files with production-code hits today, grouped as in the module doc.
/// Equality is exact: add nothing here without shrinking it elsewhere.
const ALLOWLIST: &[&str] = &[
    // 1. mtime signatures (the documented panel_live exception first).
    "crates/relay-cli/src/cmd/panel_live.rs",
    "crates/relay-engine/src/reglas/stuck.rs",
    // 2. Suffix vocabulary and DB-suffix comparisons.
    "crates/relay-core/src/legacy.rs",
    "crates/relay-engine/src/efectos_motor.rs",
    "crates/relay-engine/src/lanzador/encolar.rs",
    "crates/relay-engine/src/lanzador/reconciliar.rs",
    "crates/relay-engine/src/lanzador/vivos.rs",
    "crates/relay-engine/src/proyeccion/cupo.rs",
    "crates/relay-engine/src/vida_lecturas.rs",
    // 3. Writer `_ruta` construction (suffix carrier, no file written).
    "crates/relay-cli/src/cmd/dev_worktree.rs",
    "crates/relay-engine/src/avanzar.rs",
    "crates/relay-engine/src/lanzador/registrar.rs",
    "crates/relay-engine/src/lanzador/reserva.rs",
    "crates/relay-engine/src/motor_real.rs",
    "crates/relay-request/src/recibo_escritor.rs",
    // 4. Homonyms and descriptive labels.
    "crates/relay-cli/src/cmd/gate_ejecutar.rs",
    "crates/relay-cli/src/cmd/turn_end.rs",
    "crates/relay-observe/src/metricas/medidas.rs",
];

#[test]
fn no_new_receipt_io_outside_relay_log() {
    super::comun::ratchet(
        &PATTERNS,
        true,
        ALLOWLIST,
        "receipt/queue hits outside relay-log",
        "a reader reappeared — route it through relay_log::consultas or mostrar_* instead of adding it here",
    );
}
