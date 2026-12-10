//! FUENTE-UNICA-R3: the motor reads receipts from the event base.
//!
//! Each test stages a base row without its file (project, then drop the
//! file) or a base row shadowing a file: on main the readers only see files,
//! so the base-first assertion fails there; with R3 it passes. Every test
//! uses only APIs that already exist on main, so the failure is always the
//! assertion on the expected result.

#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use serde_json::json;

use relay_core::ids::PedidoId;

/// Project `datos` for `id`, then drop its file: the row stays without one.
fn stage_row(root: &Path, id: &str, status: &str, suffix: &str, extra: serde_json::Value) {
    let pid = PedidoId::nuevo(id).unwrap();
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    let ruta = root.join(".lanzar").join(format!("{id}{suffix}"));
    let mut datos = extra;
    datos["id"] = json!(id);
    datos["status"] = json!(status);
    datos["_sufijo"] = json!(suffix);
    datos["_ruta"] = json!(ruta.to_string_lossy().to_string());
    relay_log::proyectar_recibo(
        &mut base,
        root,
        &pid,
        &datos,
        "2026-12-10T00:00:00Z",
        "dev-test",
        &format!("fuente-unica-r3/{id}"),
    )
    .unwrap();
    drop(base);
    std::fs::remove_file(&ruta).unwrap();
    assert!(!ruta.is_file(), "staged row keeps no file");
}

fn inbox() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    (tmp, root)
}

/// Item 7: a base row without a file counts as a terminal receipt.
#[test]
fn base_row_without_file_counts_as_terminal_receipt() {
    use relay_engine::destinatario_envio::recibo_terminal;
    let (_tmp, root) = inbox();
    stage_row(&root, "P-1", "discarded", ".delivery", json!({}));
    assert!(recibo_terminal(&root, "P-1"));
    assert!(!recibo_terminal(&root, "P-2"));
}

/// Item 7 parity: a non-final base row keeps the request alive.
#[test]
fn live_base_row_keeps_the_request_alive() {
    use relay_engine::destinatario_envio::recibo_terminal;
    let (_tmp, root) = inbox();
    stage_row(&root, "P-1", "delivered", ".delivery", json!({}));
    assert!(!recibo_terminal(&root, "P-1"));
}

/// Item 6: `superseded` reads liveness from the base when the file is gone.
#[test]
fn superseded_reads_liveness_from_the_base() {
    use relay_engine::delivery::superseded;
    let (_tmp, root) = inbox();
    stage_row(&root, "T-1--A", "delivered", ".delivery", json!({}));
    let records = vec![json!({"id": "T-1--A", "ticket": "T-1"})];
    let retry = json!({"ticket": "T-1", "retry": true});
    let ids: Vec<String> = superseded(&root, &retry, "T-1--D", &records)
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, vec!["T-1--A".to_string()]);
}

/// Item 2: a queue entry resolves through its base row when the row tracks
/// the same file.
#[test]
fn queue_entry_resolves_through_its_base_row() {
    use relay_engine::proyeccion::leer_cola;
    let (_tmp, root) = inbox();
    std::fs::write(
        root.join(".lanzar").join("X.json"),
        json!({"id": "X", "ticket": "T", "status": "pending", "session": "ses_file"}).to_string(),
    )
    .unwrap();
    stage_row(
        &root,
        "X",
        "launching",
        ".json",
        json!({"ticket": "T", "session": "ses_base"}),
    );
    std::fs::write(
        root.join(".lanzar").join("X.json"),
        json!({"id": "X", "ticket": "T", "status": "pending", "session": "ses_file"}).to_string(),
    )
    .unwrap();
    let cola = leer_cola(&root);
    assert_eq!(cola.len(), 1);
    assert_eq!(cola[0].0, "X.json");
    assert_eq!(cola[0].2["session"], json!("ses_base"));
}

/// Item 5: expiring a claim writes its discarded row through the base.
#[test]
fn expired_claim_projects_its_discard_row() {
    use relay_engine::avanzar::vencer_lanzamientos;
    let (_tmp, root) = inbox();
    let dir = root.join(".lanzar");
    let id = "T-1--PM-x--1";
    std::fs::write(
        dir.join(format!("{id}.json.claim")),
        json!({"id": id, "ticket": "T-1", "pm": "PM-x", "status": "launching"}).to_string(),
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
    let descartado: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join(format!("{id}.json.discarded"))).unwrap(),
    )
    .unwrap();
    assert_eq!(descartado["status"], json!("discarded"));
    let base = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
    assert_eq!(
        relay_log::consultas::estado_fila(&base, id).as_deref(),
        Some("discarded")
    );
}

/// Item 1: a base row without a file joins the receipt walk.
#[test]
fn db_only_receipt_joins_the_rama_pr_walk() {
    use relay_engine::lanzador::rama_pr::recibos;
    let (_tmp, root) = inbox();
    std::fs::write(
        root.join(".lanzar").join("P-1.delivery"),
        json!({"id": "P-1", "ticket": "T", "status": "delivered", "branch": "b-1"}).to_string(),
    )
    .unwrap();
    stage_row(
        &root,
        "P-2",
        "delivered",
        ".delivery",
        json!({"ticket": "T", "branch": "b-2"}),
    );
    let mut ids: Vec<String> = recibos(&root).iter().map(|r| r.id.clone()).collect();
    ids.sort();
    assert_eq!(ids, vec!["P-1".to_string(), "P-2".to_string()]);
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
    stage_row(&root, "P-2", "discarded", ".delivery", json!({}));
    let mut ids: Vec<String> = recibos_de(&root).iter().map(|(id, _)| id.clone()).collect();
    ids.sort();
    assert_eq!(ids, vec!["P-1".to_string(), "P-2".to_string()]);
}
