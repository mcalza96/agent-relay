//! REQUEST-STATES-CLEAN C7: `relay request reconcile --dry-run` lists every
//! request whose `recibos` row and event projection disagree (recycled
//! table-only in FUENTE-UNICA-R4); without the flag it projects the event
//! state into the row. Additive only.

#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn binario() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

fn inbox() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    (tmp, root)
}

fn reconcile(root: &Path, extra: &[&str]) -> (Option<i32>, String, String) {
    let mut args = vec![
        "request".to_string(),
        "reconcile".to_string(),
        "--inbox".to_string(),
        root.to_string_lossy().to_string(),
    ];
    args.extend(extra.iter().map(|s| s.to_string()));
    let salida = Command::new(binario()).args(&args).output().unwrap();
    (
        salida.status.code(),
        String::from_utf8_lossy(&salida.stdout).trim().to_string(),
        String::from_utf8_lossy(&salida.stderr).trim().to_string(),
    )
}

#[test]
fn seco_sin_fuentes_no_lista_nada() {
    let (_tmp, root) = inbox();
    let (rc, out, _) = reconcile(&root, &["--dry-run"]);
    assert_eq!(rc, Some(0), "{out}");
    assert!(out.contains("0 desacuerdos"), "{out}");
}

/// Stages one request whose `recibos` row (`lanzado`) and event projection
/// (`Descartado` → `discarded`) disagree, entirely in the table.
fn desacuerdo_tabla_evento(root: &Path) {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES('X1--PM-t--001', ?1, 'h', '.delivery', '2026-12-01T00:00:00Z')",
        [serde_json::json!({"id": "X1--PM-t--001", "status": "lanzado"}).to_string()],
    )
    .unwrap();
    base.execute(
        "INSERT INTO pedidos(id, datos, ts) VALUES ('X1--PM-t--001', ?1, '2026-12-01T00:00:00Z')",
        [serde_json::json!({"id": "X1--PM-t--001", "ticket": "X1", "rama": "dev/x", "pr": null, "intentos": [], "estado": "Descartado"}).to_string()],
    )
    .unwrap();
}

#[test]
fn seco_lista_la_tabla_contra_el_evento() {
    let (_tmp, root) = inbox();
    desacuerdo_tabla_evento(&root);
    let (rc, out, _) = reconcile(&root, &["--dry-run"]);
    assert_eq!(rc, Some(0), "{out}");
    assert!(out.contains("X1--PM-t--001"), "{out}");
    assert!(out.contains("tabla=lanzado"), "{out}");
    assert!(out.contains("evento=discarded"), "{out}");
    assert!(out.contains("1 desacuerdos"), "{out}");
}

#[test]
fn sin_seco_proyecta_el_evento_en_la_tabla() {
    let (_tmp, root) = inbox();
    desacuerdo_tabla_evento(&root);
    let (rc, out, _) = reconcile(&root, &[]);
    assert_eq!(rc, Some(0), "{out}");
    assert!(out.contains("1 proyectados"), "{out}");
    // The row now carries the event state; no compat file is written (R4).
    let base = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
    let pid = relay_core::ids::PedidoId::nuevo("X1--PM-t--001").unwrap();
    let recibo = relay_log::mostrar_recibo(&base, &root, &pid)
        .unwrap()
        .expect("projected row");
    assert_eq!(recibo["status"], "discarded");
    assert!(!root.join(".lanzar/X1--PM-t--001.delivery").exists());
}
