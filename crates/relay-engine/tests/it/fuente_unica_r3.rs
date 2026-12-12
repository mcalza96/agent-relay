//! FUENTE-UNICA-R3: the engine readers take receipts and queue stages from
//! the base (`relay_log::consultas` / `mostrar_*`), never from their own
//! `.lanzar` walks.
//!
//! Each test stages a base row without its file (project, then drop the
//! file): on main the readers below only saw files, so the row was
//! invisible and the assertion failed; with R3 the table answers. Tests
//! use only APIs that already exist on main, so the failure is always the
//! assertion on the expected result.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use serde_json::json;

use relay_core::ids::PedidoId;

/// Project `datos` for `id` at `suffix`, then drop its file: the row stays
/// without one (R2: staged as history through `importar_recibo`).
/// Returns the inbox root.
fn stage_row(
    root: &Path,
    id: &str,
    status: &str,
    suffix: &str,
    ts: &str,
    extra: serde_json::Value,
) {
    let pid = PedidoId::nuevo(id).unwrap();
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    let ruta = root.join(".lanzar").join(format!("{id}{suffix}"));
    let mut datos = extra;
    datos["id"] = json!(id);
    datos["status"] = json!(status);
    datos["_sufijo"] = json!(suffix);
    datos["_ruta"] = json!(ruta.to_string_lossy().to_string());
    relay_log::importar_recibo(
        &mut base,
        root,
        &pid,
        &datos,
        ts,
        "dev-test",
        &format!("fuente-unica-r3/{id}"),
    )
    .unwrap();
    drop(base);
    let _ = std::fs::remove_file(&ruta); // R4: the projector writes no file any more
    assert!(!ruta.is_file(), "staged row keeps no file");
}

fn inbox() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    (tmp, root)
}

/// Item 5: `superseded` reads liveness from the base when the file is gone;
/// a final base row excludes its attempt.
#[test]
fn superseded_reads_liveness_from_the_base() {
    use relay_engine::delivery::superseded;
    let (_tmp, root) = inbox();
    stage_row(
        &root,
        "T-1--A",
        "delivered",
        ".delivery",
        "2026-12-10T00:00:00Z",
        json!({}),
    );
    stage_row(
        &root,
        "T-1--B",
        "discarded",
        ".delivery",
        "2026-12-10T00:00:00Z",
        json!({}),
    );
    let records = vec![
        json!({"id": "T-1--A", "ticket": "T-1"}),
        json!({"id": "T-1--B", "ticket": "T-1"}),
    ];
    let retry = json!({"ticket": "T-1", "retry": true});
    let ids: Vec<String> = superseded(&root, &retry, "T-1--D", &records)
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, vec!["T-1--A".to_string()]);
}

/// Item 6: a base row without a file counts as a terminal receipt under
/// the canonical finals; a legacy `verified` file keeps counting.
#[test]
fn base_row_without_file_counts_as_terminal_receipt() {
    use relay_engine::destinatario_envio::recibo_terminal;
    let (_tmp, root) = inbox();
    stage_row(
        &root,
        "P-1",
        "discarded",
        ".delivery",
        "2026-12-10T00:00:00Z",
        json!({}),
    );
    stage_row(
        &root,
        "P-2",
        "delivered",
        ".delivery",
        "2026-12-10T00:00:00Z",
        json!({}),
    );
    stage_row(
        &root,
        "P-3",
        "closed",
        ".delivery",
        "2026-12-10T00:00:00Z",
        json!({}),
    );
    std::fs::write(
        root.join(".lanzar").join("P-4.delivery"),
        json!({"id": "P-4", "status": "verified"}).to_string(),
    )
    .unwrap();
    assert!(recibo_terminal(&root, "P-1"), "discarded row is final");
    assert!(!recibo_terminal(&root, "P-2"), "delivered row is live");
    assert!(recibo_terminal(&root, "P-3"), "closed row is final");
    assert!(
        recibo_terminal(&root, "P-4"),
        "verified file stays terminal"
    );
    assert!(!recibo_terminal(&root, "P-9"));
}

/// Items 1/11/13: queue stages answer from base rows without files —
/// `leer_cola` lists them, `en_cola` matches by id and by ticket, and a
/// claim row sustains the stuck wait while a delivery row does not.
#[test]
fn queue_stages_answer_from_base_rows() {
    use relay_engine::proyeccion::leer_cola;
    use relay_engine::vida_lecturas::en_cola;
    let (_tmp, root) = inbox();
    stage_row(
        &root,
        "Q-1",
        "launching",
        ".json.claim",
        "2026-12-10T00:00:00Z",
        json!({"ticket": "T-9", "session": "ses_base"}),
    );
    stage_row(
        &root,
        "Q-2",
        "delivered",
        ".delivery",
        "2026-12-10T00:00:00Z",
        json!({}),
    );
    std::fs::write(
        root.join(".lanzar").join("Q-3.json"),
        json!({"id": "Q-3", "ticket": "T-3", "session": "ses_gap"}).to_string(),
    )
    .unwrap();

    let cola = leer_cola(&root);
    let nombres: Vec<&str> = cola.iter().map(|(n, _, _)| n.as_str()).collect();
    assert!(
        nombres.contains(&"Q-1.json.claim") && nombres.contains(&"Q-3.json"),
        "{nombres:?}"
    );
    assert!(!nombres.iter().any(|n| n.contains("Q-2")), "{nombres:?}");
    let q1 = cola.iter().find(|(n, _, _)| n == "Q-1.json.claim").unwrap();
    assert_eq!(q1.2["session"], json!("ses_base"));

    assert_eq!(
        en_cola(&root, Some("Q-1"), None),
        Some(relay_engine::vida::Estado::Encolado)
    );
    assert_eq!(
        en_cola(&root, None, Some("T-9")),
        Some(relay_engine::vida::Estado::Encolado),
        "ticket-only lookup also rides the base row"
    );

    assert!(relay_engine::stuck::queue_held(&root, "Q-1"));
    assert!(!relay_engine::stuck::queue_held(&root, "Q-2"));
}

/// Item 1 parity: on the same suffix the row document wins over a drifted
/// queue file (table-first, like every other reader since R1).
#[test]
fn queue_row_wins_over_drifted_file_on_the_same_suffix() {
    use relay_engine::proyeccion::leer_cola;
    let (_tmp, root) = inbox();
    stage_row(
        &root,
        "Q-1",
        "launching",
        ".json.claim",
        "2026-12-10T00:00:00Z",
        json!({"session": "ses_base"}),
    );
    std::fs::write(
        root.join(".lanzar").join("Q-1.json.claim"),
        json!({"id": "Q-1", "status": "launching", "session": "ses_file"}).to_string(),
    )
    .unwrap();
    let cola = leer_cola(&root);
    assert_eq!(cola.len(), 1, "{cola:?}");
    assert_eq!(cola[0].2["session"], json!("ses_base"));
}

/// Item 4: a fileless claim row past its deadline expires through the
/// single writer — the discarded file lands and the base row moves with
/// it — while a claim whose base row is already final never expires again.
#[test]
fn expired_claim_row_projects_its_discard_and_final_rows_skip() {
    use relay_engine::avanzar::vencer_lanzamientos;
    let (_tmp, root) = inbox();
    let dir = root.join(".lanzar");
    let id = "T-1--PM-x--1";
    stage_row(
        &root,
        id,
        "launching",
        ".json.claim",
        "2020-01-01T00:00:00Z",
        json!({"ticket": "T-1", "pm": "PM-x"}),
    );
    // A leftover claim file behind a final row: never re-expires.
    stage_row(
        &root,
        "T-1--PM-x--9",
        "discarded",
        ".delivery",
        "2026-12-10T00:00:00Z",
        json!({}),
    );
    std::fs::write(
        dir.join("T-1--PM-x--9.json.claim"),
        json!({"id": "T-1--PM-x--9", "ticket": "T-1", "pm": "PM-x", "status": "launching"})
            .to_string(),
    )
    .unwrap();

    let ahora = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
        + 3600.0;
    assert_eq!(
        vencer_lanzamientos(&root, ahora, 900.0),
        vec![id.to_string()]
    );
    // FUENTE-UNICA-R4: the discard lands in the row only (no file).
    let base = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
    let pid = PedidoId::nuevo(id).unwrap();
    let descartado: serde_json::Value = relay_log::mostrar_recibo(&base, &root, &pid)
        .unwrap()
        .expect("discard row");
    assert_eq!(descartado["status"], json!("discarded"));
    assert_eq!(descartado["motivo"], json!("launch failed"));
    assert_eq!(
        relay_log::consultas::estado_fila(&base, id).as_deref(),
        Some("discarded"),
        "the row moved with the file"
    );
    drop(base);
    assert!(
        dir.join("T-1--PM-x--9.json.claim").is_file(),
        "final row: leftover claim left for the queue cut (R5)"
    );
    assert!(
        !dir.join("T-1--PM-x--9.json.discarded").is_file(),
        "final row: no second discard written"
    );
}

/// Item 10: a base row without a file joins `recibos_de`.
#[test]
fn db_only_delivery_joins_recibos_de() {
    use relay_engine::resuelto_io::recibos_de;
    let (_tmp, root) = inbox();
    std::fs::write(
        root.join(".lanzar").join("P-1.delivery"),
        json!({"id": "P-1", "status": "closed", "pr": 7}).to_string(),
    )
    .unwrap();
    stage_row(
        &root,
        "P-2",
        "discarded",
        ".delivery",
        "2026-12-10T00:00:00Z",
        json!({}),
    );
    let mut ids: Vec<String> = recibos_de(&root).iter().map(|(id, _)| id.clone()).collect();
    ids.sort();
    assert_eq!(ids, vec!["P-1".to_string(), "P-2".to_string()]);
}
