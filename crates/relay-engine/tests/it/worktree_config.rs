//! RUST-93B1: the worktree family's config reads answer like the Python did.
//!
//! Parity fixtures mirror `paridad93b1.py` (run before the migration): the
//! same `gestion/inbox` layouts, the same expected mailboxes and topes.
//! Full answers are pinned as inline `insta` snapshots; the broken-config
//! recipes only assert their shape (they carry the tempdir path).

#![allow(clippy::unwrap_used)]

use relay_engine::firma_ops::{op_policy, op_sign};
use relay_engine::ops_worktree::{buzones_op, config_valida_op, topes_op};
use serde_json::{json, Value};
use std::path::PathBuf;
use tempfile::TempDir;

const TOML_CONFIG: &str = r#"
merge_autoriza = ["po", "tecnica"]

[roles.po]
buzon = "PO-test"

[roles.tecnica]
buzon = "tec-test"

[topes]
reglas_entrega_s = 45
ocupada_frescura_s = 100
"#;

/// `(guard, gestion, inbox)`; `toml`/`legado` are file contents when present.
fn gestion(toml: Option<&str>, legado: Option<&str>) -> (TempDir, PathBuf, PathBuf) {
    let guard = TempDir::new().unwrap();
    let gestion = guard.path().join("gestion");
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    if let Some(toml) = toml {
        std::fs::create_dir_all(gestion.join(".agent-relay")).unwrap();
        std::fs::write(gestion.join(".agent-relay").join("proyecto.toml"), toml).unwrap();
    }
    if let Some(legado) = legado {
        std::fs::write(gestion.join("umbrales.json"), legado).unwrap();
    }
    (guard, gestion, inbox)
}

fn texto(respuesta: &Value, clave: &str) -> String {
    respuesta
        .get(clave)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

#[test]
fn buzones_sin_config_dan_los_historicos() {
    let (_g, _gestion, inbox) = gestion(None, None);
    let base = inbox.to_string_lossy().to_string();
    insta::assert_snapshot!(serde_json::to_string_pretty(&buzones_op(&json!({"base": base}))).unwrap(), @r#"
    {
      "buzones": {
        "po": "PO",
        "tecnica": "claude"
      }
    }
    "#);
    assert_eq!(
        buzones_op(&json!({"base": base, "rol": "po"})),
        json!({"buzon": "PO"})
    );
    assert_eq!(
        buzones_op(&json!({"base": base, "rol": "urgencias"})),
        json!({"buzon": Value::Null})
    );
}

#[test]
fn buzones_con_config_leen_los_declarados() {
    let (_g, _gestion, inbox) = gestion(Some(TOML_CONFIG), None);
    let base = inbox.to_string_lossy().to_string();
    insta::assert_snapshot!(serde_json::to_string_pretty(&buzones_op(&json!({"base": base}))).unwrap(), @r#"
    {
      "buzones": {
        "po": "PO-test",
        "tecnica": "tec-test"
      }
    }
    "#);
    assert_eq!(
        texto(
            &buzones_op(&json!({"base": base, "rol": "tecnica"})),
            "buzon"
        ),
        "tec-test"
    );
}

#[test]
fn topes_sin_config_dan_defaults_y_constantes() {
    let (_g, _gestion, inbox) = gestion(None, None);
    let respuesta = topes_op(&json!({"base": inbox.to_string_lossy()}));
    assert_eq!(
        respuesta.get("topes"),
        Some(&json!({
            "ocupada_frescura_s": 900,
            "reglas_entrega_s": 120,
        }))
    );
    assert_eq!(
        respuesta.get("constantes"),
        Some(&json!({
            "seg_por_min": 60.0,
            "linea_quieta_min": 30.0,
            "libro_gate_avisos_k": 20,
        }))
    );
}

#[test]
fn topes_con_config_aplican_toml_y_legado() {
    let (_g, _gestion, inbox) = gestion(Some(TOML_CONFIG), None);
    insta::assert_snapshot!(serde_json::to_string_pretty(&topes_op(&json!({"base": inbox.to_string_lossy()}))).unwrap(), @r#"
    {
      "constantes": {
        "libro_gate_avisos_k": 20,
        "linea_quieta_min": 30.0,
        "seg_por_min": 60.0
      },
      "topes": {
        "ocupada_frescura_s": 100,
        "reglas_entrega_s": 45
      }
    }
    "#);
    let (_g, _gestion, inbox) = gestion(None, Some(r#"{"reglas_entrega_s": 33}"#));
    let respuesta = topes_op(&json!({"base": inbox.to_string_lossy()}));
    assert_eq!(
        respuesta.pointer("/topes/reglas_entrega_s"),
        Some(&json!(33))
    );
    assert_eq!(
        respuesta.pointer("/topes/ocupada_frescura_s"),
        Some(&json!(900))
    );
}

#[test]
fn topes_invalidos_caen_al_default() {
    let toml = "[topes]\nreglas_entrega_s = true\n";
    let (_g, _gestion, inbox) = gestion(Some(toml), None);
    let respuesta = topes_op(&json!({"base": inbox.to_string_lossy()}));
    assert_eq!(
        respuesta.pointer("/topes/reglas_entrega_s"),
        Some(&json!(120))
    );
}

#[test]
fn config_rota_da_receta_en_una_linea() {
    let (_g, gestion, inbox) = gestion(Some("esto no es toml [[[\n"), None);
    let base = inbox.to_string_lossy().to_string();
    let valida = config_valida_op(&json!({"base": base}));
    let motivo = texto(&valida, "motivo");
    assert!(motivo.contains("TOML roto"), "motivo: {motivo}");
    assert!(!motivo.contains('\n'), "motivo: {motivo}");
    let error = texto(&buzones_op(&json!({"base": base, "rol": "po"})), "error");
    assert!(error.contains("TOML roto"), "error: {error}");
    let project = gestion.to_string_lossy().to_string();
    let policy = op_policy(&json!({"ui": true, "project": project})).unwrap();
    assert!(
        texto(&policy, "error").contains("TOML roto"),
        "policy: {policy}"
    );
    let topes = topes_op(&json!({"base": base}));
    assert!(
        texto(&topes, "error").contains("TOML roto"),
        "topes: {topes}"
    );
}

#[test]
fn config_valida_ok_sin_config_y_con_config() {
    let (_g, _gestion, inbox) = gestion(None, None);
    assert_eq!(
        config_valida_op(&json!({"base": inbox.to_string_lossy()})),
        json!({"motivo": Value::Null})
    );
    let (_g, _gestion, inbox) = gestion(Some(TOML_CONFIG), None);
    assert_eq!(
        config_valida_op(&json!({"base": inbox.to_string_lossy()})),
        json!({"motivo": Value::Null})
    );
}

#[test]
fn policy_resuelve_project_desde_disco() {
    let (_g, gestion, _inbox) = gestion(Some(TOML_CONFIG), None);
    let project = gestion.to_string_lossy().to_string();
    let ui = op_policy(&json!({"ui": true, "project": project})).unwrap();
    assert_eq!(ui.get("roles"), Some(&json!(["po", "tecnica"])));
    let sin_ui = op_policy(&json!({"ui": false, "project": project})).unwrap();
    assert_eq!(sin_ui.get("roles"), Some(&json!(["tecnica"])));
}

#[test]
fn sign_resuelve_buzones_desde_disco() {
    let (_g, gestion, inbox) = gestion(Some(TOML_CONFIG), None);
    let sha = "a".repeat(40);
    let respuesta = op_sign(&json!({
        "op": "request.sign",
        "pr": 7,
        "sha": sha,
        "root": inbox.to_string_lossy(),
        "project": gestion.to_string_lossy(),
        "ui": true,
        "frenos": [],
        "filas": [],
        "misma": {},
        "sesion_por_buzon": {},
    }))
    .unwrap();
    // No rows: the policy recipe (not a config error) proves the mailboxes
    // and `merge_autoriza` resolved from disk.
    let error = texto(&respuesta, "error");
    assert!(error.contains("faltan aprobaciones"), "error: {error}");
    assert!(error.contains("po, tecnica"), "error: {error}");
}
