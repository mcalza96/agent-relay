//! RUST-67: `relay log --payload-json` sirve las consultas a la proyeccion.
//!
//! En main `log` solo entiende `import|verify`: estos tests fallan ahi con
//! el codigo de salida (2) en la asercion, no con un error de compilacion.
//! La semilla entra por el camino real (`request transition`, RUST-22).

use std::path::{Path, PathBuf};
use std::process::Command;

fn binario() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

/// Escribe un recibo `.delivery` por el escritor unico. Falla si no sale 0.
fn transicionar(inbox: &Path, id: &str, status: &str, pr: i64, linea: Option<&str>) {
    let ruta = inbox.join(".lanzar").join(format!("{id}.delivery"));
    let mut datos = serde_json::json!({
        "id": id, "status": status, "pr": pr,
        "_ruta": ruta.to_string_lossy(),
    });
    if let Some(linea) = linea {
        datos["linea"] = serde_json::Value::String(linea.to_string());
    }
    if status == "closed" {
        // B2: closing without a verified withdrawal needs the explicit mark.
        datos["sin_merge"] = serde_json::Value::Bool(true);
    }
    let carga = serde_json::json!({
        "id": id, "datos": datos,
        "inbox": inbox.to_string_lossy(), "origen": "test-log-consultas",
    });
    let salida = Command::new(binario())
        .args([
            "request",
            "transition",
            "--payload-json",
            &serde_json::to_string(&carga).unwrap_or_default(),
        ])
        .output()
        .unwrap_or_else(|e| panic!("sin binario: {e:?}"));
    assert_eq!(
        salida.status.code(),
        Some(0),
        "transition {id}: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
}

/// Una consulta del puente: `(rc, stdout recortado)`.
fn consulta(carga: &serde_json::Value) -> (Option<i32>, String) {
    let salida = Command::new(binario())
        .args([
            "log",
            "--payload-json",
            &serde_json::to_string(carga).unwrap_or_default(),
        ])
        .output()
        .unwrap_or_else(|e| panic!("sin binario: {e:?}"));
    let texto = String::from_utf8_lossy(&salida.stdout).trim().to_string();
    (salida.status.code(), texto)
}

fn semilla() -> tempfile::TempDir {
    let temporal = tempfile::TempDir::new().unwrap_or_else(|e| panic!("sin tempdir: {e:?}"));
    let inbox = temporal.path().join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).unwrap_or_else(|e| panic!("sin .lanzar: {e:?}"));
    transicionar(&inbox, "P1", "delivered", 7, Some("x"));
    transicionar(&inbox, "P2", "delivered", 7, None);
    transicionar(&inbox, "P3", "encolado", 7, Some("y"));
    transicionar(&inbox, "P4", "closed", 7, Some("x"));
    temporal
}

fn con_inbox(temporal: &tempfile::TempDir, op: &str, pr: Option<i64>) -> serde_json::Value {
    let mut carga = serde_json::json!({
        "op": op,
        "inbox": temporal.path().join("inbox").to_string_lossy(),
    });
    if let Some(pr) = pr {
        carga["pr"] = serde_json::json!(pr);
    }
    carga
}

#[test]
fn pedidos_de_pr_une_solo_los_delivered() {
    let temporal = semilla();
    let (rc, texto) = consulta(&con_inbox(&temporal, "consultas.pedidos_de_pr", Some(7)));
    assert_eq!(rc, Some(0), "{texto}");
    assert_eq!(texto, r#"{"ids":["P1","P2"]}"#);
}

#[test]
fn vivos_excluye_el_cerrado() {
    let temporal = semilla();
    let (rc, texto) = consulta(&con_inbox(&temporal, "consultas.vivos", None));
    assert_eq!(rc, Some(0), "{texto}");
    assert_eq!(texto, r#"{"ids":["P1","P2","P3"]}"#);
}

#[test]
fn por_linea_agrupa_los_no_finales() {
    let temporal = semilla();
    let (rc, texto) = consulta(&con_inbox(&temporal, "consultas.por_linea", None));
    assert_eq!(rc, Some(0), "{texto}");
    assert_eq!(texto, r#"{"por_linea":{"x":["P1"],"y":["P3"]}}"#);
}

#[test]
fn op_desconocido_es_mal_uso() {
    let temporal = semilla();
    let (rc, _) = consulta(&con_inbox(&temporal, "consultas.no_existe", None));
    assert_eq!(rc, Some(2));
}
