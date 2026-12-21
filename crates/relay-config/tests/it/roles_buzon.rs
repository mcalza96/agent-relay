//! NR-BOARD-SIN-ENGINE: `es_pm` / `roles_de_buzon` moved from
//! `relay_engine_servicio::wakeup_config` to `relay_config::roles`; the asserts
//! that lived in the engine wakeup paridad test live here now.
//!
//! PO-BUZON-UNICO adds the owner ratchet: role mailboxes are declared in the
//! management and resolved only by this crate, and `tecnica` without a
//! declaration reads the PO mailbox.
#![allow(clippy::expect_used)]

use relay_config::{roles, ProyectoConfig};
use std::path::{Path, PathBuf};

fn entrada(buzon: Option<&str>) -> roles::RolEntrada {
    roles::RolEntrada {
        buzon: buzon.map(str::to_string),
        ..roles::RolEntrada::default()
    }
}

#[test]
fn sin_config_rige_lo_historico() {
    let cfg = ProyectoConfig::vacia();
    assert!(roles::es_pm("PO", &cfg));
    // The mailbox name decides nothing: `PM-algo` without a role is not managed.
    assert!(!roles::es_pm("PM-algo", &cfg));
    assert!(!roles::es_pm("dato", &cfg));
    assert!(roles::roles_de_buzon("tec", &cfg).is_empty());
}

#[test]
fn un_buzon_pm_solo_es_gestionado_si_un_rol_lo_declara() {
    let mut cfg = ProyectoConfig::vacia();
    assert!(!roles::es_pm("PM-algo", &cfg));
    cfg.roles
        .insert("pm-algo".to_string(), entrada(Some("PM-algo")));
    assert!(roles::es_pm("PM-algo", &cfg));
    assert!(!roles::es_pm("PM-otro", &cfg));
}

#[test]
fn con_tecnica_declarada() {
    let mut cfg = ProyectoConfig::vacia();
    cfg.roles
        .insert("tecnica".to_string(), entrada(Some("tec")));
    // A declared role mailbox is managed, whatever its name.
    assert!(roles::es_pm("tec", &cfg));
    assert_eq!(roles::roles_de_buzon("tec", &cfg), vec!["tecnica"]);
    assert_eq!(roles::roles_de_buzon("PO", &cfg), vec!["po"]);
}

/// PO-BUZON-UNICO (dueño 2026-12-18): without a `[roles.tecnica]` the
/// technical mailbox is the PO's, never a hard-coded `claude`.
#[test]
fn tecnica_sin_declarar_lee_el_buzon_del_po() {
    let mut cfg = ProyectoConfig::vacia();
    assert_eq!(
        roles::buzon_de_rol(&cfg.roles_vigentes(), "tecnica"),
        Some("PO")
    );
    cfg.roles
        .insert("po".to_string(), entrada(Some("PO-de-prueba")));
    assert_eq!(
        roles::buzon_de_rol(&cfg.roles_vigentes(), "tecnica"),
        Some("PO-de-prueba")
    );
    cfg.roles
        .insert("tecnica".to_string(), entrada(Some("TEC-de-prueba")));
    assert_eq!(
        roles::buzon_de_rol(&cfg.roles_vigentes(), "tecnica"),
        Some("TEC-de-prueba")
    );
}

/// Whether `codigo` names `nombre` as a whole identifier (`REPO_POR_DEFECTO`
/// does not name `PO_POR_DEFECTO`).
fn nombra(codigo: &str, nombre: &str) -> bool {
    let une = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut desde = 0;
    while let Some(i) = codigo[desde..].find(nombre) {
        let ini = desde + i;
        let fin = ini + nombre.len();
        if !une(codigo[..ini].chars().next_back()) && !une(codigo[fin..].chars().next()) {
            return true;
        }
        desde = fin;
    }
    false
}

fn archivos_rs(crates: &Path) -> Vec<PathBuf> {
    let mut pila: Vec<PathBuf> = std::fs::read_dir(crates)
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
    archivos
}

/// ROLES-SIN-PREFIJO-PM: the role of a mailbox comes from `[roles]`, never
/// from a `PM-` prefix in its name.
#[test]
fn el_prefijo_pm_no_decide_un_rol() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let patron = "starts_with(\"PM-\")";
    let mut malos = Vec::new();
    for archivo in archivos_rs(&raiz.join("crates")) {
        let texto = std::fs::read_to_string(&archivo).expect("rs file");
        for (n, linea) in texto.lines().enumerate() {
            let codigo = linea.split("//").next().unwrap_or_default();
            if codigo.contains(patron) {
                malos.push(format!("{}:{}", archivo.display(), n + 1));
            }
        }
    }
    assert!(
        malos.is_empty(),
        "el rol de un buzón sale de la config, no del prefijo PM-:\n{}",
        malos.join("\n")
    );
}

/// PO-BUZON-UNICO: the historic mailbox constant is private to the single
/// resolver of `relay-config`; no other crate names it and this crate never
/// re-exports it as public API.
#[test]
fn los_buzones_historicos_son_privados_del_resolver_unico() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // Shipped code only (`crates/*/src`), like the `single_writer` ratchet:
    // tests may name the constants to assert this very rule.
    let archivos = archivos_rs(&raiz.join("crates"));
    assert!(!archivos.is_empty(), "no Rust files under crates/");
    let mut malos = Vec::new();
    for archivo in archivos {
        let en_resolver = archivo.starts_with(raiz.join("crates/relay-config/src"));
        let texto = std::fs::read_to_string(&archivo).expect("rs file");
        for (n, linea) in texto.lines().enumerate() {
            let codigo = linea.split("//").next().unwrap_or_default();
            if !nombra(codigo, "PO_POR_DEFECTO") {
                continue;
            }
            if !en_resolver {
                malos.push(format!(
                    "{}:{}: PO_POR_DEFECTO fuera de relay-config",
                    archivo.display(),
                    n + 1
                ));
            } else if codigo.trim_start().starts_with("pub ") {
                malos.push(format!(
                    "{}:{}: PO_POR_DEFECTO público",
                    archivo.display(),
                    n + 1
                ));
            }
        }
    }
    assert!(
        malos.is_empty(),
        "los buzones históricos solo viven en el resolver de relay-config:\n{}",
        malos.join("\n")
    );
}

/// PO-BUZON-UNICO: outside `relay-config` nothing names a role mailbox as a
/// fallback. The value is declared in the management at each moment, so a
/// hard-coded `PO`/`claude` default is exactly the bug this ticket deletes.
#[test]
fn ningun_crate_nombra_un_buzon_de_rol() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut patrones: Vec<String> = Vec::new();
    for rol in ["\"po\"", "\"tecnica\""] {
        for buzon in ["\"PO\"", "\"claude\""] {
            patrones.push(format!("{rol} => {buzon}"));
        }
    }
    for buzon in ["\"PO\"", "\"claude\""] {
        patrones.push(format!("unwrap_or({buzon})"));
        patrones.push(format!("unwrap_or_else(|| {buzon}"));
    }
    let mut malos = Vec::new();
    for archivo in archivos_rs(&raiz.join("crates")) {
        if archivo.starts_with(raiz.join("crates/relay-config/src")) {
            continue;
        }
        let texto = std::fs::read_to_string(&archivo).expect("rs file");
        for (n, linea) in texto.lines().enumerate() {
            let codigo = linea.split("//").next().unwrap_or_default();
            for patron in &patrones {
                if codigo.contains(patron) {
                    malos.push(format!("{}:{}: {patron}", archivo.display(), n + 1));
                }
            }
        }
    }
    assert!(
        malos.is_empty(),
        "un buzón de rol se resuelve en relay-config, nunca con un literal:\n{}",
        malos.join("\n")
    );
}
