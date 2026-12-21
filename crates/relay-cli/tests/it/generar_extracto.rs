//! SKILL-DEV-EXTRACTO: `relay generar` deja el extracto del dev en
//! `.agent-relay/`, generado desde la skill y sin nombrarla completa.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[test]
fn generar_escribe_el_extracto_del_dev_sin_nombrar_la_skill() {
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("app");
    std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
    std::fs::write(app.join(".agent-relay/proyecto.toml"), "gate = \"true\"\n").unwrap();
    let salida = relay_core::testkit::bin::relay!()
        .args(["generar"])
        .arg(&app)
        .output()
        .unwrap();
    assert!(
        salida.status.success(),
        "generar falla: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
    let texto =
        std::fs::read_to_string(app.join(".agent-relay/EXTRACTO-DEV.md")).expect("extracto dev");
    for titulo in [
        "## Entrega",
        "## Evidencia literal",
        "## Prohibido",
        "## Antes de tocar código (regla 13)",
        "## Tests rápidos",
    ] {
        assert!(texto.contains(titulo), "falta {titulo}:\n{texto}");
    }
    assert!(
        !texto.contains("SKILL.md") && !texto.contains("references/"),
        "el extracto nombra la skill completa:\n{texto}"
    );
    assert!(
        texto.contains("Do not raise the timeout"),
        "falta la instrucción de fondo:\n{texto}"
    );
    assert!(
        !texto.contains("long enough timeout"),
        "sobra la instrucción de subir el timeout:\n{texto}"
    );
}
