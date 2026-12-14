//! ROOT-INBOX-UNICO: `require_inbox` es el gemelo único de resolución de
//! raíz de buzón (reemplaza al `raiz_buzon` de relay-config).
//!
//! - Un directorio que ya es buzón (tiene `.relay/` o `.lanzar/`) queda igual.
//! - Una gestión cuyo `inbox/` es buzón resuelve a `<gestion>/inbox`.
//! - Cualquier otra raíz falla nombrando la ruta con
//!   «no es un buzón de agent-relay», incluido el fail-closed del gemelo
//!   (`not_inbox_reason`: checkout git, inbox anidado).

#![allow(clippy::expect_used)]

use relay_core::inbox::require_inbox;

#[test]
fn deja_el_buzon_tal_cual() {
    let tmp = tempfile::tempdir().expect("tempdir");
    for marca in [".relay", ".lanzar"] {
        let buzon = tmp.path().join(marca.trim_start_matches('.'));
        std::fs::create_dir_all(buzon.join(marca)).expect("buzon");
        let esperado = std::fs::canonicalize(&buzon).expect("canonico");
        assert_eq!(require_inbox(&buzon), Ok(esperado), "{marca}");
    }
}

#[test]
fn resuelve_la_gestion_a_su_inbox() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = tmp.path().join("gestion");
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).expect("inbox");
    let esperado = std::fs::canonicalize(&inbox).expect("canonico");
    assert_eq!(require_inbox(&gestion), Ok(esperado.clone()));
    // El inbox mismo no se re-resuelve.
    assert_eq!(require_inbox(&inbox), Ok(esperado));
}

#[test]
fn falla_nombrando_la_ruta() {
    let tmp = tempfile::tempdir().expect("tempdir");
    // Ni buzon ni gestion con uno: dir pelado.
    let pelado = tmp.path().join("pelado");
    std::fs::create_dir_all(&pelado).expect("pelado");
    // Gestion con `inbox/` que no es buzon: tampoco vale.
    let gestion = tmp.path().join("gestion");
    std::fs::create_dir_all(gestion.join("inbox")).expect("inbox vacio");
    // Checkout git sin buzon: el fail-closed del gemelo también lo rechaza.
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(repo.join(".git")).expect("git");
    for raiz in [&pelado, &gestion, &repo] {
        let err = require_inbox(raiz).expect_err("no es buzon");
        assert!(err.contains("no es un buzón de agent-relay"), "{err}");
        assert!(err.contains(&raiz.to_string_lossy().into_owned()), "{err}");
    }
}
