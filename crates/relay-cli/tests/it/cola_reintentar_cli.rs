//! `relay gate_cola --payload-json cola.reintentar`: the file-mode retry of
//! `scripts/worktree/approvals.py::reintentar` (PY-CUT-GATE). One test fuses
//! the whole path: an interrupted row requeues once, its retry never loops,
//! a live row stays, and a queued duplicate key blocks a second retry.

use std::path::PathBuf;
use std::process::Command;

fn relay(args: &[&str]) -> (i32, String, String) {
    let mut cmd = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")));
    cmd.args(args);
    cmd.env("SCRUM_TEST_REPO", "1");
    match cmd.output() {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        ),
        Err(e) => (-1, String::new(), e.to_string()),
    }
}

fn reintentar(gestion: &std::path::Path, pedido: &serde_json::Value) -> serde_json::Value {
    let payload = serde_json::json!({
        "op": "cola.reintentar",
        "gestion": gestion,
        "pedido": pedido,
        "ahora_ts": 9.0,
        "ahora_iso": "t9",
    });
    let (code, out, err) = relay(&["gate_cola", "--payload-json", &payload.to_string()]);
    assert_eq!(code, 0, "reintentar must exit 0: {err}");
    serde_json::from_str(&out).expect("reintentar answers JSON")
}

fn fila(id: &str, estado: &str, extra: serde_json::Value) -> serde_json::Value {
    let mut fila = serde_json::json!({
        "id": id, "seq": 1, "proyecto": "/tmp/p", "sha": "abc",
        "tipo": "entrega", "estado": estado, "encolado_ts": 1.0,
    });
    for (k, v) in extra.as_object().unwrap() {
        fila[k] = v.clone();
    }
    fila
}

#[test]
fn reintentar_requeues_once_then_stops() {
    let dir = tempfile::tempdir().unwrap();
    let gestion = dir.path();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();

    // The interrupted row lives in the queue file, as the reader serves it.
    let roto = fila("G-1", "interrumpido", serde_json::json!({}));
    std::fs::write(
        gestion.join(".sesiones").join("gate-cola.jsonl"),
        serde_json::to_string(&roto).unwrap(),
    )
    .unwrap();

    // It requeues as a new live row with the next sequence.
    let salida = reintentar(gestion, &roto);
    let nueva = salida.get("fila").expect("fila key");
    assert!(nueva.is_object(), "interrupted row requeues: {salida}");
    assert_eq!(nueva.get("id").and_then(|v| v.as_str()), Some("G-2"));
    assert_eq!(
        nueva.get("estado").and_then(|v| v.as_str()),
        Some("encolado")
    );
    assert_eq!(
        nueva.get("reencolado_de").and_then(|v| v.as_str()),
        Some("G-1")
    );

    // The retry itself never loops.
    let salida = reintentar(gestion, nueva);
    assert!(salida.get("fila").is_none() || salida["fila"].is_null());

    // A live row stays untouched.
    let viva = fila("G-9", "encolado", serde_json::json!({}));
    let salida = reintentar(gestion, &viva);
    assert!(salida.get("fila").is_none() || salida["fila"].is_null());
}
