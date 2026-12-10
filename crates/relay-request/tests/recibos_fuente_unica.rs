//! FUENTE-UNICA-R1: receipt readers go through the single reader.
//!
//! A projected row without its file still answers (table first, file as the
//! fallback). On the file-only code these assertions fail with `[]` /
//! a missing id instead of the expected receipt: that is the regression lock.

use serde_json::json;
use std::fmt::Debug;

fn fail<T, E: Debug>(resultado: Result<T, E>) -> T {
    match resultado {
        Ok(value) => value,
        Err(error) => panic!("setup failed: {error:?}"),
    }
}

const ID: &str = "FUENTE-UNICA-R1--PM-test--001";
const PR: u64 = 7;

fn table_only() -> (tempfile::TempDir, std::path::PathBuf) {
    let tmp = fail(tempfile::tempdir());
    let root = tmp.path().to_path_buf();
    let base = fail(relay_log::conectar(&relay_log::ruta_db(&root)));
    let data = json!({"id": ID, "status": "delivered", "pr": PR});
    let text = fail(serde_json::to_string(&data));
    fail(base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, 'h', '.delivery', '2026-12-10T00:00:00Z')",
        rusqlite::params![ID, text],
    ));
    drop(base);
    (tmp, root)
}

#[test]
fn table_row_without_file_answers_pedidos_de_pr() {
    let (_tmp, root) = table_only();
    assert_eq!(
        relay_request::recibos::pedidos_de_pr(&root, PR),
        vec![ID.to_string()]
    );
}

#[test]
fn table_row_without_file_answers_leer_recibos() {
    let (_tmp, root) = table_only();
    let receipts = relay_request::recibos::leer_recibos(&root);
    let status = receipts
        .get(ID)
        .and_then(|v| v.get("status"))
        .and_then(|v| v.as_str());
    assert_eq!(status, Some("delivered"));
}

#[test]
fn file_only_receipt_still_answers_without_database() {
    let tmp = fail(tempfile::tempdir());
    let root = tmp.path().to_path_buf();
    let dir = root.join(".lanzar");
    fail(std::fs::create_dir_all(&dir));
    let id = "FUENTE-UNICA-R1--PM-test--002";
    let data = json!({"id": id, "status": "delivered", "pr": PR});
    fail(std::fs::write(
        dir.join(format!("{id}.delivery")),
        fail(serde_json::to_string(&data)),
    ));
    assert_eq!(
        relay_request::recibos::pedidos_de_pr(&root, PR),
        vec![id.to_string()]
    );
}
