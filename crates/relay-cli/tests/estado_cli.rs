//! ESTADO-NATIVO: `relay estado <inbox> --rol R` answers natively with the
//! pending work of that role's mailbox (it used to die in Python).

use std::process::Command;

#[test]
fn estado_is_native_and_reads_the_mailbox_of_the_role() {
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path().join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    let salida = Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(["estado", &inbox.to_string_lossy(), "--rol", "PM-a"])
        .current_dir(dir.path())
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
}

#[test]
fn estado_rejects_an_unknown_flag() {
    let salida = Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(["estado", "--nada"])
        .output()
        .unwrap();
    assert_eq!(salida.status.code(), Some(2));
}
