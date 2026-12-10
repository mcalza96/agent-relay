#![allow(clippy::expect_used)]
//! `docs/MAQUINA.md` is byte-identical to what `relay maquina` generates.
//!
//! The contract table lives in `relay_core::maquina` only; the committed doc
//! is a rendering of it. These tests pin the gate criterion: the file the
//! repo carries must match `render_doc` exactly, cover every state and event,
//! and carry the writer rule. A new state or event fails here until the
//! catalog in `maquina.rs` covers it.

use relay_core::maquina;

fn all_state_names() -> Vec<&'static str> {
    vec![
        "Alta",
        "Encolado",
        "Trabajando",
        "Entregado",
        "EnRevision",
        "PrAbierta",
        "Firmada",
        "EnColaMerge",
        "Mergeado",
        "Cerrado",
        "Detenido",
        "Caido",
        "Devuelto",
        "Descartado",
    ]
}

fn all_event_names() -> Vec<&'static str> {
    vec![
        "Lanzado",
        "Arrancado",
        "Entregado",
        "ARevision",
        "PrAbierta",
        "Firmada",
        "EncoladaMerge",
        "Mergeada",
        "Cerrado",
        "Detenido",
        "Caido",
        "Devuelto",
        "Descartado",
        "Reintentado",
        "GateTerminado",
    ]
}

fn committed_doc() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join(maquina::DOC_PATH);
    std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("read {}", path.display()))
}

#[test]
fn generated_doc_matches_the_committed_file() {
    let rendered = maquina::render_doc().expect("fixed fixtures render");
    assert_eq!(rendered, committed_doc(), "run `relay maquina`");
}

#[test]
fn doc_covers_every_state_and_event() {
    let doc = committed_doc();
    assert_eq!(all_state_names().len(), 14, "one fixture per state");
    assert_eq!(all_event_names().len(), 15, "one fixture per event");
    for state in all_state_names() {
        assert!(
            doc.contains(&format!("| {state} |")),
            "table has no row for {state}"
        );
    }
    for event in all_event_names() {
        assert!(
            doc.contains(&format!("| {event} |")) || doc.contains(&format!("- {event}\n")),
            "doc names no {event}"
        );
    }
}

#[test]
fn doc_states_the_writer_rule() {
    let doc = committed_doc();
    assert!(
        doc.contains(maquina::SINGLE_WRITER_CRATE),
        "doc names the single writer"
    );
    assert!(
        doc.contains(maquina::EVENT_STORE_FILE),
        "doc names the event store"
    );
    assert!(
        doc.contains("crates/relay-core/src/maquina.rs"),
        "doc points at the table"
    );
}

#[test]
fn doc_is_clean_text() {
    let doc = committed_doc();
    assert!(doc.ends_with('\n'), "ends with one newline");
    assert!(!doc.ends_with("\n\n"), "no trailing blank line");
    for (i, line) in doc.lines().enumerate() {
        assert!(
            !line.ends_with(' ') && !line.ends_with('\t'),
            "line {} has trailing whitespace",
            i + 1
        );
    }
    let again = maquina::render_doc().expect("render is deterministic");
    assert_eq!(again, doc, "render is deterministic");
}

#[test]
fn prompt_section_states_the_writer_rule_and_table_home() {
    let section = maquina::prompt_section().expect("fixed fixtures render");
    assert!(!section.contains('\n'), "one short paragraph");
    for state in all_state_names() {
        assert!(section.contains(state), "section names {state}");
    }
    assert!(
        section.contains(maquina::SINGLE_WRITER_CRATE),
        "section names the single writer"
    );
    assert!(
        section.contains(maquina::EVENT_STORE_FILE),
        "section names the event store"
    );
    assert!(
        section.contains("crates/relay-core/src/maquina.rs"),
        "section points at the table"
    );
    assert!(
        section.contains(maquina::DOC_PATH),
        "section points at the contract doc"
    );
}
