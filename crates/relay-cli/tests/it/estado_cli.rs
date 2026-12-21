//! ESTADO-NATIVO: `relay estado <inbox> --rol R` answers natively with the
//! pending work of that role's mailbox (it used to die in Python).

#[test]
fn estado_is_native_and_reads_the_mailbox_of_the_role() {
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path().join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    let casa = dir.path().join("casa");
    std::fs::create_dir_all(&casa).unwrap();
    std::fs::write(
        casa.join("config.toml"),
        "[topes]\ndevs_maquina = 6\nrevisores_maquina = 3\n",
    )
    .unwrap();
    let salida = relay_core::testkit::bin::relay!(dir.path())
        .args(["estado", &inbox.to_string_lossy(), "--rol", "PM-a"])
        .current_dir(dir.path())
        .env("AGENT_RELAY_DIR", &casa)
        .env("RELAY_DESDE_RUST", "1")
        .output()
        .unwrap();
    let texto = String::from_utf8_lossy(&salida.stdout);
    assert_eq!(
        salida.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&salida.stderr)
    );
    assert!(texto.starts_with("PM-a:"), "{texto}");
    assert!(texto.contains("entregas:"), "{texto}");
    // REVISORES-FUERA-DEL-CUPO: both lanes, each against its own cap.
    assert!(texto.contains("cupo: devs 0/6 · revisores 0/3"), "{texto}");
}

#[test]
fn estado_rejects_an_unknown_flag() {
    let salida = relay_core::testkit::bin::relay!()
        .args(["estado", "--nada"])
        .output()
        .unwrap();
    assert_eq!(salida.status.code(), Some(2));
}
