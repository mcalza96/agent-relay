//! Fixture helper (RONDA-POR-HEAD): a delivered receipt written as a file
//! also gets its events, because the PR head is read from the events only
//! (`relay_log::head_vigente`), never from the receipt file. A receipt
//! that carries the PM's `revision` ok over its PR head also gets the
//! `Approved{pm}` that `revisar ok` records (EVENTO-APROBADA: the queue
//! only takes an approved head and never writes the approval itself).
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
    drop(base);
    aprobar_revision(root, doc);
}

/// Records the `Approved{pm}` of a receipt whose `revision` ok covers its
/// PR head, as `revisar ok` does; any other receipt records nothing.
pub fn aprobar_revision(root: &Path, doc: &serde_json::Value) {
    let id = doc["id"].as_str().expect("id");
    let revision = &doc["revision"];
    let head = doc["pr_head"].as_str();
    if revision["veredicto"] != "ok" || !doc["pr"].is_u64() || revision["commit"].as_str() != head {
        return;
    }
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).expect("eventos.db");
    let evento = relay_core::evento::Evento::Approved {
        pedido: relay_core::ids::PedidoId::nuevo(id).expect("pedido"),
        head: relay_core::ids::Sha::nuevo(head.expect("head")).expect("sha"),
        source: relay_core::evento::ApprovalSource::Pm,
        actor: relay_core::evento::Actor::nuevo(revision["por"].as_str().unwrap_or("PM-x"))
            .expect("actor"),
        en: relay_core::evento::Instante::nuevo("2026-12-19T00:00:00Z").expect("instant"),
        harness: None,
        sesion: None,
        nota: None,
    };
    let n = relay_log::consultas::next_event_id(&base).unwrap_or(1);
    relay_log::registrar(&mut base, &evento, &format!("test/aprobada/{id}#{n}"), None)
        .expect("approval event");
}
