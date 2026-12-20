//! Paridad con `scripts/wakeup/` (RUST-93B3): esperados capturados por el Python
//! sobre estas fixtures (sin config: histórico; con proyecto.toml: `[roles]`/`[topes]`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::wakeup_config;

const PROYECTO_F2: &str = "[roles.po]\nbuzon = \"PO\"\n\
    [roles.tecnica]\nbuzon = \"tec\"\nacciones = []\n\
    [por_defecto.tecnica]\nbuzon = \"tec\"\n\
    [topes]\npm_rotar_tokens = 123.0\ndp_tope_reenvios = 7\n\
    ventana_wake_s = 60\ndp_aviso_max_mensajes = 3\ndp_aviso_max_chars = 100\n\
    bloqueo_stale_min = 42\ninactividad_min = 61\ndp_turno_sin_tokens_s = 301\n";

fn arbol_f2() -> tempfile::TempDir {
    let arbol = tempfile::tempdir().unwrap();
    let inbox = arbol.path().join("inbox");
    std::fs::create_dir_all(arbol.path().join(".agent-relay")).unwrap();
    std::fs::create_dir_all(&inbox).unwrap();
    std::fs::write(arbol.path().join(".agent-relay/proyecto.toml"), PROYECTO_F2).unwrap();
    arbol
}

#[test]
fn sin_config_rige_lo_historico() {
    let arbol = tempfile::tempdir().unwrap();
    let inbox = arbol.path().join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    let cfg = wakeup_config::leer_para(Some(&inbox)).unwrap();
    assert_eq!(relay_config::po_de(&cfg), "PO");
    assert!(wakeup_config::gestionada("PO", &cfg));
    // A `PM-` name without a role in the config is not managed.
    assert!(!wakeup_config::gestionada("PM-algo", &cfg));
    assert!(!wakeup_config::gestionada("tec", &cfg));
    let (h, m) = wakeup_config::harness_modelo("tecnica", &cfg);
    assert_eq!((h, m), (None, None));
    let sin_base = wakeup_config::leer_para(None).unwrap();
    assert_eq!(relay_config::po_de(&sin_base), "PO");
}

#[test]
fn con_config_mandan_los_roles() {
    let arbol = arbol_f2();
    let inbox = arbol.path().join("inbox");
    let cfg = wakeup_config::leer_para(Some(&inbox)).unwrap();
    assert_eq!(relay_config::po_de(&cfg), "PO");
    assert!(wakeup_config::gestionada("tec", &cfg));
    assert!(!wakeup_config::gestionada("dato", &cfg));
}
