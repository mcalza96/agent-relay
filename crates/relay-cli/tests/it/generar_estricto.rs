//! CONFIG-DESFASE-BINARIO: `relay generar` valida en estricto.
//!
//! Una clave mal escrita debe seguir fallando en `generar` (que atrapa
//! errores de tipeo antes de escribir el árbol), aunque todos los demás
//! lectores la toleren por venir de un binario anterior.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::Command;

#[test]
fn generar_falla_sobre_una_clave_mal_escrita() {
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("app");
    let dir = app.join(".agent-relay");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("proyecto.toml"),
        "gate = \"true\"\n[mapa]\ncomando = \"x\"\nconsultaa = \"y\"\n",
    )
    .unwrap();
    let salida = Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(["generar"])
        .arg(&app)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&salida.stderr);
    assert_eq!(
        salida.status.code(),
        Some(1),
        "generar falla sobre la clave mal escrita: stderr={stderr}"
    );
    assert!(
        stderr.contains("consultaa"),
        "el error nombra la clave mal escrita: {stderr}"
    );
    assert!(
        !dir.join("ORG.md").exists(),
        "sin validación estricta no se escribe el árbol"
    );
}
