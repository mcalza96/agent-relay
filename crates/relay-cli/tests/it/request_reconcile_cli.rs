//! REQUEST-STATES-CLEAN C7: `relay request reconcile --dry-run` lists every
//! request whose receipt, `recibos` row and launch log disagree; without the
//! flag it projects the event state. Additive only.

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

#[test]
fn seco_lista_el_recibo_contra_la_cola() {
    let (_tmp, root) = inbox();
    std::fs::write(
        root.join(".lanzar/X1.delivery"),
        serde_json::json!({"id": "X1", "status": "lanzado"}).to_string(),
    )
    .unwrap();
    std::fs::write(
        root.join(".lanzar/X1.json.blocked"),
        serde_json::json!({"id": "X1", "status": "bloqueado"}).to_string(),
    )
    .unwrap();
    let (rc, out, _) = reconcile(&root, &["--dry-run"]);
    assert_eq!(rc, Some(0), "{out}");
    assert!(out.contains("X1"), "{out}");
    assert!(out.contains("archivo=lanzado"), "{out}");
    assert!(out.contains("lanzamiento=bloqueado"), "{out}");
    assert!(out.contains("1 desacuerdos"), "{out}");
}

#[test]
fn sin_seco_y_sin_evento_no_proyecta() {
    let (_tmp, root) = inbox();
    std::fs::write(
        root.join(".lanzar/X1.delivery"),
        serde_json::json!({"id": "X1", "status": "lanzado"}).to_string(),
    )
    .unwrap();
    std::fs::write(
        root.join(".lanzar/X1.json.blocked"),
        serde_json::json!({"id": "X1", "status": "bloqueado"}).to_string(),
    )
    .unwrap();
    let (rc, out, _) = reconcile(&root, &[]);
    assert_eq!(rc, Some(0), "{out}");
    assert!(out.contains("sin evento"), "{out}");
    let recibo: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join(".lanzar/X1.delivery")).unwrap())
            .unwrap();
    assert_eq!(recibo["status"], "lanzado");
}
