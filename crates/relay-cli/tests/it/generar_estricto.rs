//! CONFIG-DESFASE-BINARIO: `relay generar` valida en estricto.
//!
//! Una clave mal escrita debe seguir fallando en `generar` (que atrapa
//! errores de tipeo antes de escribir el árbol), aunque todos los demás
//! lectores la toleren por venir de un binario anterior.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[test]
fn generar_falla_sobre_una_clave_mal_escrita() {
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("app");
    let dir = app.join(".agent-relay");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("proyecto.toml"),
        "gate = \"true\"\n[mapa]\nconsulta = \"x\"\nconsultaa = \"y\"\n",
    )
    .unwrap();
    let salida = relay_core::testkit::bin::relay!()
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

/// A config that exists but is not readable text is not a missing config:
/// `relay update` relies on this exit code to leave the project pending.
#[test]
fn generar_fails_on_a_config_it_cannot_read() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join(".agent-relay");
    std::fs::create_dir_all(&dir).unwrap();
    // UTF-16, what a PowerShell redirection writes.
    std::fs::write(dir.join("proyecto.toml"), b"\xff\xfeg\0a\0t\0e\0").unwrap();
    let output = relay_core::testkit::bin::relay!()
        .arg("generar")
        .arg(tmp.path())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("proyecto.toml"), "{stderr}");
    assert!(!dir.join("ORG.md").exists());
}
