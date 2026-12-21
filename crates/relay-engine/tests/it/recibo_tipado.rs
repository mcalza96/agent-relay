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

/// Records an `Approved` over `head` in the event log for the delivered
/// requests of `pr` (the one source the merge readers consult). Every
/// `.delivery` file under `root` is imported first, so a fixture that only
/// wrote the file still has its request in the log.
pub fn aprobar(
    root: &Path,
    pr: u64,
    head: &str,
    source: relay_core::evento::ApprovalSource,
    actor: &str,
    nota: Option<&str>,
) {
    use relay_core::evento::{Actor, Evento, Instante};
    use relay_core::ids::{PedidoId, Sha};
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).expect("eventos.db");
    let dir = root.join(".lanzar");
    for entrada in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let ruta = entrada.path();
        if ruta.extension().and_then(|e| e.to_str()) != Some("delivery") {
            continue;
        }
        let Ok(texto) = std::fs::read_to_string(&ruta) else {
            continue;
        };
        let Ok(doc) = serde_json::from_str::<serde_json::Value>(&texto) else {
            continue;
        };
        let Some(id) = doc["id"].as_str() else {
            continue;
        };
        let Ok(pedido) = PedidoId::nuevo(id) else {
            continue;
        };
        let n = relay_log::consultas::next_event_id(&base).unwrap_or(1);
        let _ = relay_log::importar_recibo(
            &mut base,
            root,
            &pedido,
            &doc,
            "2026-12-19T00:00:00Z",
            "test",
            &format!("test/recibo/{id}#{n}"),
        );
    }
    let ids = relay_request::recibos::pedidos_de_pr(root, pr);
    for id in ids {
        let n = relay_log::consultas::next_event_id(&base).unwrap_or(1);
        let evento = Evento::Approved {
            pedido: PedidoId::nuevo(&id).expect("pedido"),
            head: Sha::nuevo(head).expect("sha"),
            source,
            actor: Actor::nuevo(actor).expect("actor"),
            en: Instante::nuevo("2026-12-19T00:00:00Z").expect("instant"),
            harness: None,
            sesion: None,
            nota: nota.map(str::to_string),
            sin_revisores: None,
        };
        relay_log::registrar(&mut base, &evento, &format!("test/aprobada/{id}#{n}"), None)
            .expect("approval event");
    }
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
        sin_revisores: None,
    };
    let n = relay_log::consultas::next_event_id(&base).unwrap_or(1);
    relay_log::registrar(&mut base, &evento, &format!("test/aprobada/{id}#{n}"), None)
        .expect("approval event");
}
