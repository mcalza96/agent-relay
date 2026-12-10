//! Paridad con `scripts/wakeup/` (RUST-93B3): esperados capturados por el Python
//! sobre estas fixtures (sin config: histórico; con proyecto.toml: `[roles]`/`[topes]`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::wakeup_config::{
    self, ARRANQUE_ESPERA_S, ARRANQUE_POLL_S, CUOTA_REANUDAR_MIN, DESPERTAR_POLL_S, MIN_POR_HORA,
    MS_POR_SEG, REAP_ALARMA_S, SEG_POR_MIN, TOKENS_MUESTREO_CADA_S,
};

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
fn constantes_igual_que_python() {
    assert_eq!(TOKENS_MUESTREO_CADA_S, 600.0);
    assert_eq!(ARRANQUE_ESPERA_S, 60.0);
    assert_eq!(ARRANQUE_POLL_S, 2.0);
    assert_eq!(DESPERTAR_POLL_S, 20.0);
    assert_eq!(CUOTA_REANUDAR_MIN, 60.0);
    assert_eq!(REAP_ALARMA_S, 30.0);
    assert_eq!(SEG_POR_MIN, 60.0);
    assert_eq!(MIN_POR_HORA, 60.0);
    assert_eq!(MS_POR_SEG, 1000.0);
}

#[test]
fn sin_config_rige_lo_historico() {
    let arbol = tempfile::tempdir().unwrap();
    let inbox = arbol.path().join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    let cfg = wakeup_config::leer_para(Some(&inbox)).unwrap();
    assert_eq!(wakeup_config::po_de(&cfg), "PO");
    assert!(wakeup_config::es_pm("PO", &cfg));
    assert!(wakeup_config::es_pm("PM-algo", &cfg));
    assert!(!wakeup_config::es_pm("dato", &cfg));
    assert!(wakeup_config::gestionada("PO", &cfg));
    assert!(wakeup_config::gestionada("PM-algo", &cfg));
    assert!(!wakeup_config::gestionada("tec", &cfg));
    assert!(wakeup_config::roles_de_buzon("tec", &cfg).is_empty());
    let (h, m) = wakeup_config::harness_modelo("tecnica", &cfg);
    assert_eq!((h, m), (None, None));
    let topes = wakeup_config::topes_json(&cfg);
    assert_eq!(topes["pm_rotar_tokens"], 150000000.0);
    assert_eq!(topes["dp_tope_reenvios"], 5.0);
    assert_eq!(topes["ventana_wake_s"], 300.0);
    assert_eq!(topes["bloqueo_stale_min"], 10.0);
    let sin_base = wakeup_config::leer_para(None).unwrap();
    assert_eq!(wakeup_config::po_de(&sin_base), "PO");
    assert_eq!(
        wakeup_config::topes_json(&sin_base)["dp_tope_reenvios"],
        5.0
    );
}

#[test]
fn con_config_mandan_roles_y_topes() {
    let arbol = arbol_f2();
    let inbox = arbol.path().join("inbox");
    let cfg = wakeup_config::leer_para(Some(&inbox)).unwrap();
    assert_eq!(wakeup_config::po_de(&cfg), "PO");
    assert!(!wakeup_config::es_pm("tec", &cfg));
    assert!(wakeup_config::gestionada("tec", &cfg));
    assert!(!wakeup_config::gestionada("dato", &cfg));
    assert_eq!(wakeup_config::roles_de_buzon("tec", &cfg), vec!["tecnica"]);
    assert_eq!(wakeup_config::roles_de_buzon("PO", &cfg), vec!["po"]);
    let topes = wakeup_config::topes_json(&cfg);
    assert_eq!(topes["pm_rotar_tokens"], 123.0);
    assert_eq!(topes["dp_tope_reenvios"], 7.0);
    assert_eq!(topes["ventana_wake_s"], 60.0);
    assert_eq!(topes["dp_aviso_max_mensajes"], 3.0);
    assert_eq!(topes["dp_aviso_max_chars"], 100.0);
    assert_eq!(topes["bloqueo_stale_min"], 42.0);
    assert_eq!(topes["inactividad_min"], 61.0);
    assert_eq!(topes["dp_turno_sin_tokens_s"], 301.0);
}

#[test]
fn ficha_f2_igual_que_python() {
    let arbol = arbol_f2();
    let inbox = arbol.path().join("inbox");
    let ficha = wakeup_config::ficha_json(Some(&inbox), "tec").unwrap();
    insta::assert_snapshot!(serde_json::to_string_pretty(&ficha).unwrap(), @r#"
    {
      "es_pm": false,
      "gestionada": true,
      "harness": null,
      "modelo": null,
      "po": "PO",
      "roles": [
        "tecnica"
      ]
    }
    "#);
}

#[test]
fn topes_f2_igual_que_python() {
    let arbol = arbol_f2();
    let inbox = arbol.path().join("inbox");
    let respuesta = wakeup_config::topes_respuesta(Some(std::path::Path::new(&inbox)));
    let topes = &respuesta["topes"];
    insta::assert_snapshot!(
        format!(
            "pm_rotar_tokens={} dp_tope_reenvios={} ventana_wake_s={} \
             aviso={}/{} bloqueo={} inactividad={} turno={}",
            topes["pm_rotar_tokens"],
            topes["dp_tope_reenvios"],
            topes["ventana_wake_s"],
            topes["dp_aviso_max_mensajes"],
            topes["dp_aviso_max_chars"],
            topes["bloqueo_stale_min"],
            topes["inactividad_min"],
            topes["dp_turno_sin_tokens_s"],
        ),
        @"pm_rotar_tokens=123 dp_tope_reenvios=7 ventana_wake_s=60 aviso=3/100 bloqueo=42 inactividad=61 turno=301"
    );
}

#[test]
fn ops_wakeup_sirven_al_puente() {
    let arbol = arbol_f2();
    let base = arbol.path().join("inbox").to_string_lossy().to_string();
    let ficha = relay_engine::despertar_ops::atender(
        "despertar.wakeup_roles",
        &serde_json::json!({"base": base, "buzon": "tec"}),
    )
    .unwrap();
    assert_eq!(ficha["po"], "PO");
    assert_eq!(ficha["gestionada"], true);
    assert_eq!(ficha["es_pm"], false);
    let topes = relay_engine::despertar_ops::atender(
        "despertar.wakeup_topes",
        &serde_json::json!({"base": base}),
    )
    .unwrap();
    assert_eq!(topes["topes"]["pm_rotar_tokens"], 123.0);
}
