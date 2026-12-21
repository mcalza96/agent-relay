//! RECIBO-STUB-GATE: a complete launch whose delivery gate goes red keeps
//! its launch identity (branch/directory/base/project/…) on the receipt —
//! the gate worker goes back to `lanzado` through the receipt-writer merge,
//! never through the raw stub that used to wipe the row and orphan a
//! `.json.claim` (2026-12-12: SWEEP/R3/NUCLEO receipts left as `{id,status}`,
//! three green deliveries without a PR for over an hour).

use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

const ID: &str = "GS-1--PM-x--001";

fn correr(dir: &Path, prog: &str, args: &[&str]) -> Result<String, String> {
    let o = Command::new(prog)
        .current_dir(dir)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(format!(
            "{prog} {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// A real project whose delivery gate always fails, a complete launch
/// receipt in `en_gate`, and one queued `entrega` row: the production gate
/// worker (`gate_cola ejecutar`) runs against it.
#[test]
fn gate_entrega_rojo_conserva_el_recibo_del_lanzamiento() -> Result<(), String> {
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let base = relay_core::fs::canonical(tmp.path()).map_err(|e| e.to_string())?;
    let app = base.join("app");
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(app.join(".agent-relay")).map_err(|e| e.to_string())?;
    std::fs::write(
        app.join(".agent-relay").join("proyecto.toml"),
        "gate_entrega = [\"exit 1\"]\n",
    )
    .map_err(|e| format!("proyecto.toml: {e}"))?;
    relay_gate::arbol_generado::escribir_vigente(&app).map_err(|e| e.to_string())?;
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.email", "t@example.test"],
        &["config", "user.name", "T"],
        &["config", "commit.gpgsign", "false"],
        &["config", "core.hooksPath", "/dev/null"],
        &["add", "."],
        &["commit", "-q", "-m", "base"],
    ] {
        correr(&app, "git", args)?;
    }
    let head = correr(&app, "git", &["rev-parse", "HEAD"])?;
    // The complete launch receipt: the identity a stub must never wipe.
    let identidad = json!({
        "id": ID, "ticket": "GS-1", "status": "en_gate",
        "project": app.to_string_lossy(), "branch": format!("dev/{ID}"),
        "base": head.clone(), "gestion": gestion.to_string_lossy(),
        "directory": app.to_string_lossy(), "session": "ses-1",
        "harness": "opencode", "pm": "PM-x", "commit": head.clone(),
    });
    std::fs::write(
        root.join(".lanzar").join(format!("{ID}.delivery")),
        identidad.to_string(),
    )
    .map_err(|e| e.to_string())?;
    // One queued delivery row, as `dev_worktree entregar` enqueues it.
    let fila = json!({
        "id": "G-1", "seq": 1, "proyecto": app.to_string_lossy(),
        "sha": head, "tipo": "entrega", "etapa": "entrega", "clase": "mejora",
        "ticket": "GS-1", "quien": "PM-x", "estado": "encolado",
        "encolado_ts": 1_700_000_000.0,
        "root": root.to_string_lossy(), "request_id": ID,
        "encolado": "2024-01-01T00:00:00+00:00",
    });
    let sesiones = gestion.join(".sesiones");
    std::fs::create_dir_all(&sesiones).map_err(|e| e.to_string())?;
    std::fs::write(sesiones.join("gate-cola.jsonl"), format!("{fila}\n"))
        .map_err(|e| e.to_string())?;

    let salida = Command::new(env!("CARGO_BIN_EXE_relay"))
        .current_dir(&app)
        .env("AGENT_RELAY_TEST_REPO", "1")
        .env_remove("AGENT_RELAY_BUZON")
        .args(["gate_cola", "ejecutar", &gestion.to_string_lossy(), "G-1"])
        .output()
        .map_err(|e| e.to_string())?;
    assert!(
        salida.status.success(),
        "gate_cola ejecutar: {}",
        String::from_utf8_lossy(&salida.stderr)
    );

    // FUENTE-UNICA-R4: the red gate sends the receipt back in the table.
    let base = relay_log::conectar(&relay_log::ruta_db(&root)).map_err(|e| e.to_string())?;
    let pid = relay_core::ids::PedidoId::nuevo(ID).map_err(|e| e.to_string())?;
    let recibo: Value = relay_log::mostrar_recibo(&base, &root, &pid)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "missing receipt row".to_string())?;
    assert_eq!(
        recibo["status"], "lanzado",
        "red gate sends it back: {recibo}"
    );
    for clave in [
        "project",
        "branch",
        "base",
        "gestion",
        "directory",
        "session",
        "ticket",
    ] {
        assert_eq!(
            recibo[clave], identidad[clave],
            "{clave} survives the red gate"
        );
    }
    assert!(
        !root
            .join(".lanzar")
            .join(format!("{ID}.json.claim"))
            .exists(),
        "no orphan claim file after the red gate"
    );
    Ok(())
}
