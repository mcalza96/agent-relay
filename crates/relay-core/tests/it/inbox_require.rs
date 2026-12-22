//! ROOT-INBOX-UNICO: `require_inbox` es el gemelo único de resolución de
//! raíz de buzón (reemplaza al `raiz_buzon` de relay-config).
//!
//! - Un directorio que ya es buzón (tiene `.relay/` o `.lanzar/`) queda igual.
//! - Una gestión cuyo `inbox/` es buzón resuelve a `<gestion>/inbox`.
//! - Cualquier otra raíz falla nombrando la ruta con
//!   «no es un buzón de agent-relay», incluido el fail-closed del gemelo
//!   (`not_inbox_reason`: checkout git, inbox anidado).

#![allow(clippy::expect_used)]

use relay_core::inbox::{require_inbox, require_inbox_arg};

#[test]
fn deja_el_buzon_tal_cual() {
    let tmp = tempfile::tempdir().expect("tempdir");
    for marca in [".relay", ".lanzar"] {
        let buzon = tmp.path().join(marca.trim_start_matches('.'));
        std::fs::create_dir_all(buzon.join(marca)).expect("buzon");
        let esperado = relay_core::fs::absolute_as_typed(&buzon).expect("canonico");
        assert_eq!(require_inbox(&buzon), Ok(esperado), "{marca}");
    }
}

#[test]
fn resuelve_la_gestion_a_su_inbox() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = tmp.path().join("gestion");
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).expect("inbox");
    let esperado = relay_core::fs::absolute_as_typed(&inbox).expect("canonico");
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

const USAGE: &str = "usage: relay cmd <inbox>";

fn is_empty_dir(path: &std::path::Path) -> bool {
    std::fs::read_dir(path).expect("read dir").next().is_none()
}

#[test]
fn arg_missing_is_the_exact_usage() {
    assert_eq!(require_inbox_arg(None, USAGE), Err(USAGE.to_string()));
    assert_eq!(require_inbox_arg(Some(""), USAGE), Err(USAGE.to_string()));
}

#[test]
fn arg_flag_shaped_is_usage_naming_the_value() {
    for raw in ["--help", "-h", "--buzon"] {
        let err = require_inbox_arg(Some(raw), USAGE).expect_err("flag inbox");
        assert!(err.contains(raw), "{err}");
        assert!(err.contains(USAGE), "{err}");
    }
}

#[test]
fn arg_unknown_id_is_rejected_and_creates_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let raw = tmp.path().join("G-1").to_string_lossy().into_owned();
    let err = require_inbox_arg(Some(&raw), USAGE).expect_err("unknown id");
    assert!(err.contains("G-1"), "{err}");
    assert!(err.contains(USAGE), "{err}");
    assert!(!tmp.path().join("G-1").exists(), "no stray under {raw}");
}

#[test]
fn arg_bare_dir_without_markers_is_rejected_untouched() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let bare = tmp.path().join("bare");
    std::fs::create_dir_all(&bare).expect("bare");
    let raw = bare.to_string_lossy().into_owned();
    let err = require_inbox_arg(Some(&raw), USAGE).expect_err("bare dir");
    assert!(err.contains(USAGE), "{err}");
    assert!(is_empty_dir(&bare), "nothing created under {raw}");
}

#[test]
fn arg_mailbox_markers_pass_through() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let relay = tmp.path().join("mbox");
    std::fs::create_dir_all(relay.join(".relay")).expect("relay marker");
    let expected = relay_core::fs::absolute_as_typed(&relay).expect("canonical");
    assert_eq!(
        require_inbox_arg(Some(&relay.to_string_lossy()), USAGE),
        Ok(expected)
    );
    let view = tmp.path().join("view");
    std::fs::create_dir_all(&view).expect("view");
    std::fs::write(view.join("claude.md"), "view\n").expect("claude.md");
    let expected = relay_core::fs::absolute_as_typed(&view).expect("canonical");
    assert_eq!(
        require_inbox_arg(Some(&view.to_string_lossy()), USAGE),
        Ok(expected)
    );
}

#[test]
fn arg_gestion_resolves_to_its_marked_inbox() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = tmp.path().join("gestion");
    std::fs::create_dir_all(gestion.join("inbox").join(".relay")).expect("inbox");
    let expected = relay_core::fs::absolute_as_typed(&gestion.join("inbox")).expect("canonical");
    assert_eq!(
        require_inbox_arg(Some(&gestion.to_string_lossy()), USAGE),
        Ok(expected)
    );
    // A gestion whose inbox carries no markers is not a mailbox.
    let plain = tmp.path().join("plain");
    std::fs::create_dir_all(plain.join("inbox")).expect("plain inbox");
    require_inbox_arg(Some(&plain.to_string_lossy()), USAGE).expect_err("plain");
    assert!(is_empty_dir(&plain.join("inbox")), "nothing created");
}
