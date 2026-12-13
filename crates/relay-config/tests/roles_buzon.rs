//! NR-BOARD-SIN-ENGINE: `es_pm` / `roles_de_buzon` moved from
//! `relay_engine::wakeup_config` to `relay_config::roles`; the asserts
//! that lived in the engine wakeup paridad test live here now.

use relay_config::{roles, ProyectoConfig};

#[test]
fn sin_config_rige_lo_historico() {
    let cfg = ProyectoConfig::vacia();
    assert!(roles::es_pm("PO", &cfg));
    assert!(roles::es_pm("PM-algo", &cfg));
    assert!(!roles::es_pm("dato", &cfg));
    assert!(roles::roles_de_buzon("tec", &cfg).is_empty());
}

#[test]
fn con_tecnica_declarada() {
    let mut cfg = ProyectoConfig::vacia();
    cfg.roles.insert(
        "tecnica".to_string(),
        roles::RolEntrada {
            buzon: Some("tec".to_string()),
            harness: None,
            modelo: None,
            acciones: Vec::new(),
        },
    );
    assert!(!roles::es_pm("tec", &cfg));
    assert_eq!(roles::roles_de_buzon("tec", &cfg), vec!["tecnica"]);
    assert_eq!(roles::roles_de_buzon("PO", &cfg), vec!["po"]);
}
