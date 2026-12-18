//! NR-BOARD-SIN-ENGINE: `es_pm` / `roles_de_buzon` moved from
//! `relay_engine::wakeup_config` to `relay_config::roles`; the asserts
//! that lived in the engine wakeup paridad test live here now.
//!
//! PO-BUZON-UNICO adds the owner ratchet: the historic mailbox constants
//! stay private to this crate's single resolver.
#![allow(clippy::expect_used)]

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

/// PO-BUZON-UNICO: the historic mailbox constants are private to the
/// single resolver of `relay-config`; no other crate names them and this
/// crate never re-exports them as public API.
#[test]
fn los_buzones_historicos_son_privados_del_resolver_unico() {
    let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // Shipped code only (`crates/*/src`), like the `single_writer` ratchet:
    // tests may name the constants to assert this very rule.
    let mut pila: Vec<std::path::PathBuf> = std::fs::read_dir(raiz.join("crates"))
        .expect("crates")
        .flatten()
        .map(|e| e.path().join("src"))
        .filter(|p| p.is_dir())
        .collect();
    let mut archivos = Vec::new();
    while let Some(dir) = pila.pop() {
        for entrada in std::fs::read_dir(&dir).expect("crates").flatten() {
            let ruta = entrada.path();
            if ruta.is_dir() {
                pila.push(ruta);
            } else if ruta.extension().and_then(|e| e.to_str()) == Some("rs") {
                archivos.push(ruta);
            }
        }
    }
    assert!(!archivos.is_empty(), "no Rust files under crates/");
    let mut malos = Vec::new();
    for archivo in archivos {
        let en_resolver = archivo.starts_with(raiz.join("crates/relay-config/src"));
        let texto = std::fs::read_to_string(&archivo).expect("rs file");
        for (n, linea) in texto.lines().enumerate() {
            let codigo = linea.split("//").next().unwrap_or_default();
            for nombre in ["PO_POR_DEFECTO", "BUZON_TECNICO_HISTORICO"] {
                if !codigo.contains(nombre) {
                    continue;
                }
                if !en_resolver {
                    malos.push(format!(
                        "{}:{}: {nombre} fuera de relay-config",
                        archivo.display(),
                        n + 1
                    ));
                } else if codigo.trim_start().starts_with("pub ") {
                    malos.push(format!("{}:{}: {nombre} público", archivo.display(), n + 1));
                }
            }
        }
    }
    assert!(
        malos.is_empty(),
        "los buzones históricos solo viven en el resolver de relay-config:\n{}",
        malos.join("\n")
    );
}
