//! Fixture helper (RONDA-POR-HEAD): a delivered receipt written as a file
//! also gets its events, because the PR head is read from the events only
//! (`relay_log::head_vigente`), never from the receipt file.
#![allow(clippy::expect_used)]

use std::path::Path;

/// Writes `doc` as `.lanzar/<id>.delivery` under `root` and seeds its
/// history in the event DB through the importer (the same projection a
/// real registration leaves).
pub fn escribir(root: &Path, doc: &serde_json::Value) {
    let id = doc["id"].as_str().expect("id");
    std::fs::create_dir_all(root.join(".lanzar")).expect(".lanzar");
    std::fs::write(root.join(format!(".lanzar/{id}.delivery")), doc.to_string()).expect("file");
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).expect("eventos.db");
    let n = relay_log::consultas::next_event_id(&base).unwrap_or(1);
    relay_log::importar_recibo(
        &mut base,
        root,
        &relay_core::ids::PedidoId::nuevo(id).expect("pedido"),
        doc,
        "2026-12-19T00:00:00Z",
        "test",
        &format!("test/recibo/{id}#{n}"),
    )
    .expect("receipt events");
}
