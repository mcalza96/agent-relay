//! RUST-66 paso 2 (A2): `relay dev_worktree linea podar-remotas|sincronizar`
//! is served by the binary. No `unwrap`/`expect`: failures are asserted.

use std::path::PathBuf;
use std::process::Command;

fn relay(args: &[&str]) -> (i32, String, String) {
    match Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")))
        .args(args)
        .output()
    {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        ),
        Err(e) => (-1, String::new(), e.to_string()),
    }
}

#[test]
fn prune_with_no_lines_answers_empty_lists() {
    let dir = tempfile::tempdir().map_err(|e| e.to_string());
    let Ok(dir) = dir else {
        panic!("tempdir");
    };
    // Buzón válido con registro vacío: la lectura vacía responde como hoy.
    assert!(std::fs::create_dir_all(dir.path().join(".lanzar")).is_ok());
    let root = dir.path().to_string_lossy().to_string();
    let (code, out, err) = relay(&["dev_worktree", "linea", "podar-remotas", &root]);
    assert_eq!(code, 0, "{err}");
    let v: serde_json::Value = serde_json::from_str(out.trim()).unwrap_or_default();
    assert_eq!(v, serde_json::json!({"borradas": [], "conservadas": []}));
}

/// Replaces `test_rama_linea_remota.test_cli_pasa_la_linea`: `--linea` reaches
/// the prune (an invalid name is rejected by it, not ignored).
#[test]
fn prune_passes_the_line_name() {
    let Ok(dir) = tempfile::tempdir() else {
        panic!("tempdir");
    };
    assert!(std::fs::create_dir_all(dir.path().join(".lanzar")).is_ok());
    let root = dir.path().to_string_lossy().to_string();
    let (code, _, err) = relay(&[
        "dev_worktree",
        "linea",
        "podar-remotas",
        &root,
        "--linea",
        "../fuera",
    ]);
    assert_eq!(code, 2, "an invalid line name fails: {err}");
    assert!(err.starts_with("error: "), "{err}");
}

#[test]
fn sync_requires_a_line() {
    let Ok(dir) = tempfile::tempdir() else {
        panic!("tempdir");
    };
    assert!(std::fs::create_dir_all(dir.path().join(".lanzar")).is_ok());
    let root = dir.path().to_string_lossy().to_string();
    let (code, _, err) = relay(&["dev_worktree", "linea", "sincronizar", &root]);
    assert_eq!(code, 2);
    assert!(err.contains("linea sincronizar requiere --linea"), "{err}");
}

fn recibo(root: &std::path::Path, estado: &str) {
    let _ = std::fs::create_dir_all(root.join(".lanzar"));
    let r = serde_json::json!({"id": "P-1", "status": estado, "commit": "a".repeat(40)});
    let _ = std::fs::write(root.join(".lanzar/P-1.delivery"), r.to_string());
}

/// Current receipt: the `recibos` row first (FUENTE-UNICA-R4); the staged
/// legacy file only when no row exists yet.
fn leer(root: &std::path::Path) -> serde_json::Value {
    if let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(root)) {
        if let Ok(pid) = relay_core::ids::PedidoId::nuevo("P-1") {
            if let Ok(Some(v)) = relay_log::mostrar_recibo(&base, root, &pid) {
                return v;
            }
        }
    }
    std::fs::read_to_string(root.join(".lanzar/P-1.delivery"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Replaces `test_motor_retener.test_cli_retener_y_soltar` and
/// `test_soltar_no_despierta_ningun_consumidor`: the field is written and
/// removed, the state stays `delivered`, and nothing else is run.
#[test]
fn hold_and_release_write_only_the_reason() {
    let Ok(dir) = tempfile::tempdir() else {
        panic!("tempdir");
    };
    let root = dir.path();
    let r = root.to_string_lossy().to_string();
    recibo(root, "delivered");
    let (code, out, err) = relay(&[
        "dev_worktree",
        "retener",
        &r,
        "--pedido",
        "P-1",
        "--motivo",
        "esperando al dueño",
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("\"estado\":\"delivered\""), "{out}");
    let v = leer(root);
    assert_eq!(v["retenido"], "esperando al dueño");
    assert_eq!(v["status"], "delivered");
    let (code, _, err) = relay(&["dev_worktree", "soltar", &r, "--pedido", "P-1"]);
    assert_eq!(code, 0, "{err}");
    let v = leer(root);
    assert!(v.get("retenido").is_none(), "{v}");
    assert_eq!(v["status"], "delivered");
}

/// Replaces `test_motor_retener.test_retener_pasa_por_proyectar`.
#[test]
fn hold_refuses_a_missing_or_final_receipt() {
    let Ok(dir) = tempfile::tempdir() else {
        panic!("tempdir");
    };
    // Buzón válido: el primer caso lee un registro vacío (falta la entrega).
    assert!(std::fs::create_dir_all(dir.path().join(".lanzar")).is_ok());
    let root = dir.path();
    let r = root.to_string_lossy().to_string();
    let args = [
        "dev_worktree",
        "retener",
        &r,
        "--pedido",
        "P-1",
        "--motivo",
        "m",
    ];
    let (code, _, err) = relay(&args);
    assert_eq!(code, 2);
    assert!(err.contains("falta una entrega con commit"), "{err}");
    recibo(root, "closed");
    let (code, _, err) = relay(&args);
    assert_eq!(code, 2);
    assert!(err.contains("el recibo está en «closed»"), "{err}");
}

/// Was `test_motor_revisar::test_cli_revisar`: `revisar <id> ok|devuelve
/// --root R` is native and reaches the receipt.
#[test]
fn revisar_is_native_and_reads_id_verdict_and_root() {
    let Ok(tmp) = tempfile::tempdir() else {
        panic!("tmp")
    };
    let root = tmp.path().join("inbox");
    assert!(std::fs::create_dir_all(root.join(".lanzar")).is_ok());
    let r = root.to_str().unwrap_or_default();
    let salida = |args: &[&str]| -> (Option<i32>, String) {
        match Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")))
            .args(args)
            .env("AGENT_RELAY_BUZON", "PM-x")
            .output()
        {
            Ok(o) => (
                o.status.code(),
                String::from_utf8_lossy(&o.stderr).to_string(),
            ),
            Err(e) => (None, e.to_string()),
        }
    };
    let (code, err) = salida(&["dev_worktree", "revisar", "T-1", "quizas", "--root", r]);
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("ok o devuelve"), "{err}");
    let (code, err) = salida(&["dev_worktree", "revisar", "T-1", "ok", "--root", r]);
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("T-1"), "{err}");
    assert!(!err.contains("python"), "{err}");
}

/// Was `test_ayuda_mergear_con_pedido` and the CLI half of
/// `test_rojo_en_registro::test_mergear_acciones_dueno_sin_decision_rechaza`:
/// `mergear` is native; a PR without a request sends to a PM, a bad `--pr`
/// or a missing/double target exits 2, and `--sin-rojo`/`--candados-ok`
/// need an owner decision when the project declares the owner role.
#[test]
fn mergear_is_native_and_refuses_without_request_or_owner_decision() {
    let Ok(tmp) = tempfile::tempdir() else {
        panic!("tmp")
    };
    let root = tmp.path().join("inbox");
    assert!(std::fs::create_dir_all(root.join(".lanzar")).is_ok());
    let r = root.to_str().unwrap_or_default();
    let (code, _, err) = relay(&["dev_worktree", "mergear", r, "--pr", "x"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("--pr debe ser entero positivo"), "{err}");
    let (code, _, err) = relay(&["dev_worktree", "mergear", r]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("indica --pedido o --pr"), "{err}");
    let (code, _, err) = relay(&["dev_worktree", "mergear", r, "--pr", "7"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("crea el pedido con un PM"), "{err}");
    assert!(!err.contains("python"), "{err}");

    let cfg = root.join(".agent-relay");
    assert!(std::fs::create_dir_all(&cfg).is_ok());
    assert!(std::fs::write(
        cfg.join("proyecto.toml"),
        "[roles.dueno]\nbuzon = \"dueno\"\nacciones = [\"sin-rojo\", \"candados-ok\"]\n",
    )
    .is_ok());
    for flag in ["--sin-rojo", "--candados-ok"] {
        let o = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")))
            .args([
                "dev_worktree",
                "mergear",
                r,
                "--pr",
                "1",
                flag,
                "M-42: sin decisión",
            ])
            .env("AGENT_RELAY_BUZON", "dueno")
            .output();
        let Ok(o) = o else { panic!("spawn") };
        let err = String::from_utf8_lossy(&o.stderr).to_string();
        assert_eq!(o.status.code(), Some(2), "{err}");
        assert!(
            err.contains("exige una decisión del dueño"),
            "{flag}: {err}"
        );
    }
}

/// DW-AYUDA-NATIVOS: `dev_worktree` with no action or an unknown one answers
/// from the native router and names every live action, one per line.
#[test]
fn help_without_action_names_aprobar_and_mergear() {
    let (code, _, err) = relay(&["dev_worktree"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("aprobar"), "{err}");
    assert!(err.contains("mergear"), "{err}");
    let (code, _, err) = relay(&["dev_worktree", "noexiste"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("unknown"), "{err}");
    assert!(err.contains("aprobar"), "{err}");
    assert!(err.contains("mergear"), "{err}");
}
