//! RUST-93B2-HOJAS: paridad de `messaging.recipient` sobre la fixture de captura.
//!
//! La misma gestión que `hojas_paridad.json`: roles po/tecnica declarados y
//! cuatro entradas de sesión. Cada expectativa es la salida exacta del Python
//! capturada antes de borrarlo. Nada toca datos reales.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::destinatario::{dev_vivo, es_terminal, Lanzamiento};
use relay_engine::destinatario_envio::validar_para_envio;
use relay_engine::reacciones::Viveza;
use std::collections::HashSet;
use std::path::Path;

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::Builder::new()
        .prefix("hojas-destinatario-")
        .tempdir()
        .unwrap();
    let gest = dir.path();
    std::fs::create_dir_all(gest.join("inbox")).unwrap();
    std::fs::create_dir_all(gest.join(".agent-relay")).unwrap();
    std::fs::write(
        gest.join(".agent-relay").join("proyecto.toml"),
        "[roles.po]\nbuzon = \"PM-jefe\"\n[roles.tecnica]\nbuzon = \"PM-tec\"\n",
    )
    .unwrap();
    std::fs::write(
        gest.join("inbox").join(".pm-sessions.json"),
        r#"{"PM-x": {"id": "ses_1", "harness": "opencode"},
            "PM-vieja": {"id": "ses_0", "harness": "opencode"},
            "PM-otra": "ses_cruda",
            "PM-creating": {"creating": true, "id": "ses_c"}}"#,
    )
    .unwrap();
    dir
}

fn error(inbox: &Path, destino: &str) -> String {
    validar_para_envio(inbox, destino).unwrap_err()
}

/// `validar_cli` con registro: los buzones de rol y los registrados pasan;
/// un `PM-` sin rol ni sesión, el sistema y los devs caídos no.
#[test]
fn paridad_validar_cli_con_registro() {
    let dir = fixture();
    let inbox = dir.path().join("inbox");
    for destino in ["PM-jefe", "PM-x"] {
        assert!(validar_para_envio(&inbox, destino).is_ok(), "{destino}");
    }
    for destino in ["PM-fantasma", "PM-x PM-fantasma"] {
        assert!(
            error(&inbox, destino).starts_with(&format!(
                "destino '{destino}' sin sesión registrada ni rol válido"
            )),
            "{destino}"
        );
    }
    // `dev-9` necesita sesión ocupada.
    assert_eq!(
        error(&inbox, "dev-9"),
        "dev terminado: usa relay inbox lanzar"
    );
    assert_eq!(
        error(&inbox, "check"),
        "check es un remitente de sistema y no recibe mensajes; \
         escribe a PM-jefe (sin sesión registrada ni rol válido)"
    );
    // El alias sin buzón real sugiere los buzones válidos; el PO declarado
    // (PM-jefe) no coincide con el nombre canónico `PO`.
    assert_eq!(
        error(&inbox, "PO-otro"),
        "destino 'PO-otro' sin sesión registrada ni rol válido; \
         buzones válidos más parecidos: PM-otra, PM-tec, PM-x"
    );
    insta::assert_snapshot!("destinatario_error_alias", error(&inbox, "PO-otro"));
}

/// `dev-` vive con un dev vivo (`viveza_de` dice `Viva`) y recibo abierto,
/// como `_dev_buzon_vivo`; un harness sin respuesta no cuenta como vivo.
#[test]
fn paridad_dev_vivo() {
    let pedidos = vec![Lanzamiento {
        id: "P-1".to_string(),
        sesion: "s1".to_string(),
        estado: "lanzado".to_string(),
        ticket: "T1".to_string(),
        datos: serde_json::json!({"session": "s1"}),
    }];
    let viva = |_: &serde_json::Value| Viveza::Viva;
    let muerta = |_: &serde_json::Value| Viveza::Muerta;
    let ciega =
        |_: &serde_json::Value| Viveza::NoConsultable(relay_engine::reacciones::Razon::SinReporte);
    let ninguno = HashSet::new();
    assert!(!es_terminal("lanzado"));
    assert!(es_terminal("cerrado"));
    assert!(dev_vivo("dev-T1", &pedidos, &ninguno, &viva, &|_| {
        false
    }));
    assert!(!dev_vivo("dev-T1", &pedidos, &ninguno, &muerta, &|_| {
        false
    }));
    assert!(!dev_vivo("dev-T1", &pedidos, &ninguno, &ciega, &|_| {
        false
    }));
    assert!(!dev_vivo("dev-T1", &pedidos, &ninguno, &viva, &|_| {
        true
    }));
    assert!(!dev_vivo(
        "dev-T1",
        &pedidos,
        &HashSet::from(["s1".to_string()]),
        &viva,
        &|_| false
    ));
    assert!(!dev_vivo("dev-T2", &pedidos, &ninguno, &viva, &|_| {
        false
    }));
    assert!(!dev_vivo("PM-x", &pedidos, &ninguno, &viva, &|_| false));
}

/// Sin registro no hay manera de distinguir un buzón propio de un fantasma:
/// libres los de siempre menos los alias de rol, igual que el Python.
#[test]
fn paridad_validar_cli_sin_registro() {
    let dir = tempfile::Builder::new()
        .prefix("hojas-destinatario-vacio-")
        .tempdir()
        .unwrap();
    let inbox = dir.path().join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    assert!(validar_para_envio(&inbox, "PM-libre").is_ok());
    assert_eq!(
        error(&inbox, "PO-otro"),
        "destino 'PO-otro' sin sesión registrada ni rol válido; \
         buzones válidos más parecidos: PO"
    );
}
