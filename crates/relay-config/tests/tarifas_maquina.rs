//! TARIFAS-UNA-FUENTE: the machine holds the single tariff table
//! (`[precios]` of `~/.agent-relay/config.toml`), and each project
//! overrides it per entry from its own `.agent-relay/proyecto.toml`.
//!
//! A project without its own table values entirely off the machine one;
//! a project entry wins over the machine one; without any machine file
//! the project table still reads alone.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::HashMap;
use std::path::Path;

fn maquina_con(tabla: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("config.toml"), tabla).unwrap();
    dir
}

fn proyecto_con(tabla: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let carpeta = dir.path().join(".agent-relay");
    std::fs::create_dir_all(&carpeta).unwrap();
    std::fs::write(carpeta.join("proyecto.toml"), tabla).unwrap();
    dir
}

fn entrada_de(tabla: &HashMap<String, serde_json::Value>, modelo: &str) -> Option<f64> {
    tabla.get(modelo)?.get("entrada")?.as_f64()
}

#[test]
fn el_proyecto_sin_precios_valora_con_la_tabla_de_la_maquina() {
    let maquina = maquina_con("[precios.m-x]\nentrada = 1.0\ncache = 0.5\nsalida = 2.0\n");
    let proyecto = proyecto_con("gate = \"true\"\n");
    let tabla = relay_config::precios_efectivos_en(proyecto.path(), maquina.path());
    assert_eq!(entrada_de(&tabla, "m-x"), Some(1.0), "{tabla:?}");
}

#[test]
fn la_sobrescritura_del_proyecto_gana_sobre_la_maquina() {
    let maquina = maquina_con("[precios.m-x]\nentrada = 1.0\ncache = 0.5\nsalida = 2.0\n");
    let proyecto = proyecto_con("[precios.m-x]\nentrada = 9.0\ncache = 9.0\nsalida = 9.0\n");
    let tabla = relay_config::precios_efectivos_en(proyecto.path(), maquina.path());
    assert_eq!(entrada_de(&tabla, "m-x"), Some(9.0), "{tabla:?}");
}

#[test]
fn sin_maquina_el_proyecto_sigue_leyendo_su_tabla() {
    let ausente = Path::new("/no/existe/la-maquina-de-este-test");
    let proyecto = proyecto_con("[precios.m-x]\nentrada = 1.0\ncache = 0.5\nsalida = 2.0\n");
    let tabla = relay_config::precios_efectivos_en(proyecto.path(), ausente);
    assert_eq!(entrada_de(&tabla, "m-x"), Some(1.0), "{tabla:?}");
}

#[test]
fn sin_tablas_en_ningun_lado_la_tabla_efectiva_esta_vacia() {
    let maquina = maquina_con("[topes]\ngate_tope_s = 1\n");
    let proyecto = proyecto_con("gate = \"true\"\n");
    let tabla = relay_config::precios_efectivos_en(proyecto.path(), maquina.path());
    assert!(tabla.is_empty(), "{tabla:?}");
}
