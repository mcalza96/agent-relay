//! RETIRO-PM-POR-LINEA: ORG.md es función de los roles declarados, así que
//! un PM que se retira de `proyecto.toml` desaparece del árbol generado y no
//! queda listado por un nombre fijo en el código.
#![allow(clippy::unwrap_used, clippy::expect_used)]

fn generar(app: &std::path::Path) {
    let salida = relay_core::testkit::bin::relay!()
        .args(["generar"])
        .arg(app)
        .output()
        .unwrap();
    assert!(
        salida.status.success(),
        "generar falla: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
}

fn org(app: &std::path::Path) -> String {
    std::fs::read_to_string(app.join(".agent-relay/ORG.md")).expect("ORG.md generado")
}

#[test]
fn un_rol_retirado_de_la_config_desaparece_de_org_md() {
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("app");
    let dir = app.join(".agent-relay");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("proyecto.toml"),
        "gate = \"true\"\n[roles.pm-prueba]\nharness = \"opencode\"\n",
    )
    .unwrap();
    generar(&app);
    let texto = org(&app);
    assert!(
        texto.contains("- pm-prueba"),
        "ORG lista el rol declarado:\n{texto}"
    );

    std::fs::write(dir.join("proyecto.toml"), "gate = \"true\"\n").unwrap();
    generar(&app);
    let texto = org(&app);
    assert!(
        !texto.contains("pm-prueba"),
        "un rol retirado de la config no queda en ORG.md:\n{texto}"
    );
}
