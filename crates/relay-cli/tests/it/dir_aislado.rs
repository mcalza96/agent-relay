//! TESTS-DIR-AISLADO: la selección migrada no escribe en el
//! `AGENT_RELAY_DIR` heredado. Corre un test migrado en un proceso hijo con
//! `AGENT_RELAY_DIR` apuntando a una carpeta vigía y comprueba que la carpeta
//! queda vacía: el constructor (`relay_core::testkit::bin::relay!`) siempre
//! fija el registro de máquina en un temporal del test.
#![allow(clippy::unwrap_used)]

/// El hijo corre un test que lanza el binario (`inbox_ayuda`), con el
/// registro heredado apuntando al vigía. Si el binario usara el heredado,
/// dejaría `tiempos.jsonl` (y lo que escriba) ahí.
#[test]
fn la_seleccion_migrada_no_escribe_en_el_agent_relay_dir_heredado() {
    let vigia = tempfile::tempdir().unwrap();
    let exe = std::env::current_exe().unwrap();
    let salida = std::process::Command::new(&exe)
        .args([
            "inbox_ayuda::inbox_help_is_native_and_names_lanzar",
            "--exact",
            "--nocapture",
        ])
        .env("AGENT_RELAY_DIR", vigia.path())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&salida.stdout);
    let stderr = String::from_utf8_lossy(&salida.stderr);
    assert!(
        salida.status.success(),
        "el test migrado corre en el hijo: {stdout}\n{stderr}"
    );
    assert!(
        stdout.contains("1 passed"),
        "corrió exactamente el test migrado: {stdout}"
    );
    let escritos: Vec<String> = std::fs::read_dir(vigia.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        escritos.is_empty(),
        "el AGENT_RELAY_DIR heredado no se toca: {escritos:?}"
    );
}
