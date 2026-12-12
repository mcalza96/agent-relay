//! GESTION-SIN-FLAG: `sesiones_de` refuses a flag-shaped or missing gestion
//! and creates only `.sesiones/` inside an existing one.

#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};

#[test]
fn flag_como_gestion_es_rechazado_y_no_crea_nada() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let anterior = std::env::current_dir().expect("cwd");
    std::env::set_current_dir(tmp.path()).expect("cwd temporal");
    let resultado = relay_config::rutas::sesiones_de(Path::new("--help"));
    let creado = tmp.path().join("--help").exists();
    std::env::set_current_dir(&anterior).expect("restaurar cwd");
    let err = resultado.expect_err("--help debe ser rechazado");
    assert_eq!(err, "--help no es una carpeta de gestión");
    assert!(!creado, "--help/ no debe crearse");
}

#[test]
fn gestion_existente_recibe_solo_sesiones() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let esperado = tmp.path().join(".sesiones");
    assert_eq!(
        relay_config::rutas::sesiones_de(tmp.path()),
        Ok(esperado.clone())
    );
    assert!(esperado.is_dir());
    // Idempotent: a second call over the same gestion still succeeds.
    assert_eq!(relay_config::rutas::sesiones_de(tmp.path()), Ok(esperado));
}

#[test]
fn gestion_inexistente_o_archivo_es_rechazada() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let falta = tmp.path().join("no-existe");
    let err = relay_config::rutas::sesiones_de(&falta).expect_err("debe rechazar");
    assert!(err.ends_with("no es una carpeta de gestión"), "{err}");
    assert!(!falta.exists(), "la gestion ausente no debe crearse");

    let archivo = tmp.path().join("archivo");
    std::fs::write(&archivo, "x").expect("archivo");
    assert!(relay_config::rutas::sesiones_de(&archivo).is_err());
    assert!(!archivo.join(".sesiones").exists());
}

#[test]
fn carpeta_con_nombre_de_flag_es_rechazada_aunque_exista() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let flag: PathBuf = tmp.path().join("--help");
    std::fs::create_dir(&flag).expect("mkdir --help");
    assert!(relay_config::rutas::sesiones_de(&flag).is_err());
    assert!(!flag.join(".sesiones").exists());
}
