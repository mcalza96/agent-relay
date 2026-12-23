//! `maqueta.aprobada`: the owner's approval event of a mockup, its
//! SHA-256 pin and the routes that may carry one.

#![allow(clippy::unwrap_used)]

use relay_log::maqueta::{registrar_aprobacion, ruta_valida, sha256_hex, sha_aprobado};

#[test]
fn la_aprobacion_registra_el_sha_y_la_ultima_manda() {
    let dir = tempfile::tempdir().unwrap();
    let mut base = relay_log::conectar(&relay_log::ruta_db(dir.path())).unwrap();
    assert_eq!(sha_aprobado(&base, "maquetas/ejemplo.html"), None);
    registrar_aprobacion(
        &mut base,
        "maquetas/ejemplo.html",
        &sha256_hex(b"<html>uno</html>"),
        "2026-01-01T00:00:00Z",
        "dueno",
        relay_log::Origen::numerado("maqueta-aprobar"),
    )
    .unwrap();
    assert_eq!(
        sha_aprobado(&base, "maquetas/ejemplo.html"),
        Some(sha256_hex(b"<html>uno</html>"))
    );
    registrar_aprobacion(
        &mut base,
        "maquetas/ejemplo.html",
        &sha256_hex(b"<html>dos</html>"),
        "2026-01-02T00:00:00Z",
        "dueno",
        relay_log::Origen::numerado("maqueta-aprobar"),
    )
    .unwrap();
    assert_eq!(
        sha_aprobado(&base, "maquetas/ejemplo.html"),
        Some(sha256_hex(b"<html>dos</html>"))
    );
    assert_eq!(sha_aprobado(&base, "maquetas/otra.html"), None);
}

#[test]
fn solo_las_rutas_bajo_maquetas_html_son_validas() {
    for ruta in ["maquetas/ejemplo.html", "maquetas/sub/pantalla.html"] {
        assert!(ruta_valida(ruta), "{ruta}");
    }
    for ruta in [
        "ejemplo.html",
        "otra/ejemplo.html",
        "/maquetas/ejemplo.html",
        "maquetas/../ejemplo.html",
        "maquetas/ejemplo.txt",
        "maquetas/",
        "maquetas//ejemplo.html",
        "",
    ] {
        assert!(!ruta_valida(ruta), "{ruta}");
    }
}
