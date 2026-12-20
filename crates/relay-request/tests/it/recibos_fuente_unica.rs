//! FUENTE-UNICA-R1: readers answer from the table after the import, and
//! from the files without a base. Both branches return the same sets as the
//! old file walk (live plus archived), over one fixture.
#![allow(clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::PathBuf;

const HEAD7: &str = "7777777777777777777777777777777777777777";
const HEAD9: &str = "9999999999999999999999999999999999999999";

fn doc(id: &str, status: &str, pr: u64, head: &str) -> String {
    serde_json::json!({
        "id": id, "status": status, "pr": pr, "pr_head": head,
        "linea": "n", "ticket": id.split("--").next().unwrap_or(""),
        "branch": "dev/x", "project": "p",
    })
    .to_string()
}

/// Live A (pr 9), B (closed pr 4), C (pr 7, strictly newest); archived-only
/// D (pr 7) and E (closed pr 9).
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("inbox");
    let lanzar = root.join(".lanzar");
    let archivo = lanzar.join("archivo").join("2026-11");
    std::fs::create_dir_all(&archivo).expect("archivo");
    std::fs::create_dir_all(tmp.path().join(".sesiones")).expect("sesiones");
    let a = "T-A--PM-x--1";
    let b = "T-B--PM-x--1";
    let c = "T-C--PM-x--1";
    let d = "T-D--PM-x--1";
    let e = "T-E--PM-x--1";
    std::fs::write(
        archivo.join(format!("{d}.delivery")),
        doc(d, "delivered", 7, HEAD7),
    )
    .expect("d");
    std::fs::write(
        archivo.join(format!("{e}.delivery")),
        doc(e, "closed", 9, HEAD9),
    )
    .expect("e");
    std::fs::write(
        lanzar.join(format!("{a}.delivery")),
        doc(a, "delivered", 9, HEAD9),
    )
    .expect("a");
    std::fs::write(
        lanzar.join(format!("{b}.delivery")),
        doc(b, "closed", 4, HEAD7),
    )
    .expect("b");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    std::fs::write(
        lanzar.join(format!("{c}.delivery")),
        doc(c, "delivered", 7, HEAD7),
    )
    .expect("c");
    (tmp, root)
}

fn claves(recibos: &BTreeMap<String, serde_json::Value>) -> Vec<String> {
    recibos.keys().cloned().collect()
}

fn esperados() -> (Vec<String>, Vec<String>) {
    (
        vec![
            "T-A--PM-x--1".to_string(),
            "T-B--PM-x--1".to_string(),
            "T-C--PM-x--1".to_string(),
            "T-D--PM-x--1".to_string(),
            "T-E--PM-x--1".to_string(),
        ],
        vec!["T-C--PM-x--1".to_string(), "T-D--PM-x--1".to_string()],
    )
}

#[test]
fn readers_match_the_file_walk_without_a_base() {
    let (_tmp, root) = fixture();
    assert!(
        !relay_log::ruta_db(&root).is_file(),
        "no base in this phase"
    );
    let (todos, de_pr7) = esperados();
    let recibos = relay_log::receipts_at(&root);
    assert_eq!(claves(&recibos), todos, "live plus archived");
    assert_eq!(relay_request::recibos::pedidos_de_pr(&root, 7), de_pr7);
    assert_eq!(
        relay_request::recibos::pedidos_de_pr(&root, 9),
        vec!["T-A--PM-x--1".to_string()]
    );
    // RONDA-POR-HEAD: the head is read from the events only; without a base
    // no request has one (the table test below reads both PRs).
    assert_eq!(
        relay_request::recibos::head_registrado(&root, 7).expect("head"),
        None
    );
    let rutas: BTreeMap<String, PathBuf> = relay_log::receipts_with_path_at(&root)
        .into_iter()
        .map(|(id, ruta, _)| (id, ruta))
        .collect();
    assert!(
        rutas["T-D--PM-x--1"].to_string_lossy().contains("archivo"),
        "{:?}",
        rutas["T-D--PM-x--1"]
    );
}

#[test]
fn readers_match_the_file_walk_from_the_table() {
    let (_tmp, root) = fixture();
    let mut base = relay_log::conectar(&relay_log::ruta_db(&root)).expect("base");
    let informe = relay_log::importar(&mut base, &root).expect("importa");
    assert!(informe.sin_mapear.is_empty(), "{informe:?}");
    // RONDA-POR-HEAD: the head is read from the events. The importer gives
    // the live receipts theirs; the archived delivered D (PR 7) stands for an
    // order whose events the base already held while it was live.
    let d = "T-D--PM-x--1";
    let doc_d: serde_json::Value =
        serde_json::from_str(&doc(d, "delivered", 7, HEAD7)).expect("doc");
    relay_log::importar_recibo(
        &mut base,
        &root,
        &relay_core::ids::PedidoId::nuevo(d).expect("id"),
        &doc_d,
        "2026-11-01T00:00:00Z",
        "test",
        "test/d#1",
    )
    .expect("d events");
    drop(base);
    let (todos, de_pr7) = esperados();
    let recibos = relay_log::receipts_at(&root);
    assert_eq!(
        claves(&recibos),
        todos,
        "the table holds live plus archived"
    );
    assert_eq!(relay_request::recibos::pedidos_de_pr(&root, 7), de_pr7);
    assert_eq!(
        relay_request::recibos::pedidos_de_pr(&root, 9),
        vec!["T-A--PM-x--1".to_string()]
    );
    assert_eq!(
        relay_request::recibos::head_registrado(&root, 7).expect("head"),
        Some(HEAD7.to_string())
    );
    assert_eq!(
        relay_request::recibos::head_registrado(&root, 9).expect("head"),
        Some(HEAD9.to_string())
    );
    let rutas: BTreeMap<String, PathBuf> = relay_log::receipts_with_path_at(&root)
        .into_iter()
        .map(|(id, ruta, _)| (id, ruta))
        .collect();
    assert!(
        rutas["T-D--PM-x--1"].to_string_lossy().contains("archivo"),
        "{:?}",
        rutas["T-D--PM-x--1"]
    );
}

#[test]
fn receipt_at_reads_the_table_first_and_the_file_without_a_base() {
    let leer_recibo = |root: &std::path::Path, id: &str| relay_log::receipt_at(root, id);
    let estado = |v: Option<serde_json::Value>| {
        v.as_ref()
            .and_then(|d| d.get("status"))
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string()
    };
    // Without a base the live file answers.
    let (_tmp, root) = fixture();
    let a = "T-A--PM-x--1";
    assert_eq!(estado(leer_recibo(&root, a)), "delivered");
    // With a base the row wins even when the live file drifts.
    let mut base = relay_log::conectar(&relay_log::ruta_db(&root)).expect("base");
    relay_log::importar(&mut base, &root).expect("importa");
    drop(base);
    std::fs::write(
        root.join(".lanzar").join(format!("{a}.delivery")),
        serde_json::json!({"id": a, "status": "closed"}).to_string(),
    )
    .expect("drift");
    assert_eq!(estado(leer_recibo(&root, a)), "delivered");
    assert_eq!(leer_recibo(&root, "T-NADA--PM-x--1"), None);
}
