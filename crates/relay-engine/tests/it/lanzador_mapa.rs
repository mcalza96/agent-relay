//! `[mapa] alta` (ALTA-MAPA): the registration map of the `[mapa]` table
//! runs over the files its own commands discover, cut to `max_chars`, and
//! measures the attempt. The dev prompt carries no static map section:
//! mid-session the exploration query (`[mapa] consulta`) is the one map.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_config::proyecto::MapaCfg;
use relay_engine::lanzador::mapa;
use std::path::Path;

/// `[mapa]` from TOML text, `None` when it does not parse.
fn config_toml_texto(linea: &str, max_chars: u64, timeout_s: u64) -> Option<MapaCfg> {
    let texto = format!("[mapa]\n{linea}max_chars = {max_chars}\ntimeout_s = {timeout_s}\n");
    relay_config::proyecto::desde_texto(&texto, Path::new("proyecto.toml"))
        .ok()
        .and_then(|c| c.mapa)
}

/// `[mapa]` with `alta` in TOML.
fn config_alta(alta: &str, max_chars: u64, timeout_s: u64) -> Option<MapaCfg> {
    config_toml_texto(&format!("alta = {alta}\n"), max_chars, timeout_s)
}

/// Proyecto con un archivo real, para que el stdout del alta lo descubra.
fn proyecto_con_archivo() -> (tempfile::TempDir, String) {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("src")).unwrap();
    std::fs::write(d.path().join("src/a.rs"), "a\n").unwrap();
    let proyecto = d.path().to_str().unwrap().to_string();
    (d, proyecto)
}

#[test]
fn archivos_en_salida_reconoce_dos_puntos_y_omite_el_inexistente() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("crates/m")).unwrap();
    std::fs::write(d.path().join("crates/m/x.rs"), "x\n").unwrap();
    let raiz = d.path();
    let vistos = mapa::archivos_en_salida(
        "crates/m/x.rs:15 crates/m/x.rs: sym:29 crates/m/fantasma.rs:3",
        raiz,
    );
    assert_eq!(vistos, vec!["crates/m/x.rs".to_string()]);
}

#[test]
fn alta_sobre_el_tope_cierra_con_aviso_y_mide_truncado() {
    let (_d, proyecto) = proyecto_con_archivo();
    // 120 + 1 + 8 = 129 caracteres sobre un tope de 100.
    let salida = format!("{} src/a.rs", "Y".repeat(120));
    assert_eq!(salida.chars().count(), 129);
    let cfg = config_alta(&format!("\"echo {salida}\""), 100, 10);
    let (seccion, medicion) = mapa::generar_alta(cfg.as_ref(), "titulo t", &proyecto);
    let cuerpo = seccion.expect("el alta existe aunque pase el tope");
    assert_eq!(
        cuerpo,
        format!("{}\n[mapa truncado: 62 de 129 caracteres]", "Y".repeat(62)),
        "{cuerpo}"
    );
    assert_eq!(medicion.truncado, Some(129));
    assert_eq!(medicion.chars, 100);
    assert_eq!(medicion.motivo, None);
    assert_eq!(medicion.archivos, 1);
    // `registrar_alta` crea el directorio solo; el tick lleva el total.
    let root = tempfile::tempdir().unwrap();
    mapa::registrar_alta(root.path(), &medicion);
    let tick = std::fs::read_to_string(root.path().join(".lanzar").join("tick.log")).unwrap();
    assert!(
        tick.contains("mapa-alta proveedor=echo archivos=1 chars=100 truncado=129"),
        "{tick}"
    );
}

#[test]
fn alta_bajo_el_tope_no_avisa_ni_mide_truncado() {
    let (_d, proyecto) = proyecto_con_archivo();
    let cfg = config_alta("\"echo CORTO src/a.rs\"", 4000, 10);
    let (seccion, medicion) = mapa::generar_alta(cfg.as_ref(), "titulo t", &proyecto);
    let cuerpo = seccion.expect("bajo el tope el alta existe");
    assert_eq!(cuerpo, "CORTO src/a.rs", "{cuerpo}");
    assert!(
        !cuerpo.contains("[mapa truncado:"),
        "bajo el tope no hay aviso: {cuerpo}"
    );
    assert_eq!(medicion.truncado, None);
    let root = tempfile::tempdir().unwrap();
    mapa::registrar_alta(root.path(), &medicion);
    let tick = std::fs::read_to_string(root.path().join(".lanzar").join("tick.log")).unwrap();
    assert!(!tick.contains("truncado"), "{tick}");
}
