//! ROOT-INBOX-UNICO: un `<root>` que nombra la gestión en vez de su inbox
//! llega al registro único en vez de leer un registro vacío.
//!
//! - `revisar <id> ok --root <gestion>` sobre un pedido cuyo recibo nombra
//!   al PM se acepta (antes: `no es el dueño ()`).
//! - `reubicar <gestion> --pedido <id>` encuentra el lanzamiento único
//!   (antes: `sin lanzamiento único`).
//! - Un root que no es buzón ni gestión con uno falla con
//!   «no es un buzón de agent-relay» nombrando la ruta.

#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "descartar_mundo/mod.rs"]
mod descartar_mundo;

use descartar_mundo::{correr, Mundo, ID};

fn relay(args: &[&str], buzon: &str, gestion: Option<&str>) -> (i32, String, String) {
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.arg("dev_worktree").args(args);
    cmd.env("AGENT_RELAY_BUZON", buzon);
    if let Some(g) = gestion {
        cmd.env("AGENT_RELAY_GESTION", g);
        // The fixture plants the worktree under the registry its Repo
        // pinned (`<base>/.agent-relay`, gestion's parent); `relay!()`
        // alone would point the child at the thread-local test home, so
        // `entrada` would not recognize the directory as administered.
        if let Some(base) = std::path::Path::new(g).parent() {
            cmd.env("AGENT_RELAY_DIR", base.join(".agent-relay"));
        }
    }
    let o = cmd.output().unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).to_string(),
        String::from_utf8_lossy(&o.stderr).to_string(),
    )
}

/// `origin/main` avanza con `archivo` (la entrega commitea `hecho.txt`).
fn main_avanza(m: &Mundo, archivo: &str) {
    std::fs::write(m.app.join(archivo), "versión A\n").unwrap();
    correr(&m.app, "git", &["add", archivo]);
    correr(&m.app, "git", &["commit", "-q", "-m", "A"]);
    correr(&m.app, "git", &["push", "-q", "origin", "main"]);
    correr(&m.app, "git", &["fetch", "-q", "origin"]);
}

#[test]
fn revisar_con_root_gestion_llega_al_registro_unico() {
    let m = Mundo::nuevo();
    m.entregar("delivered");
    let gestion = m.root.parent().unwrap().to_string_lossy().to_string();
    let (code, out, err) = relay(
        &["revisar", ID, "ok", "--root", &gestion],
        "PM-a",
        Some(&gestion),
    );
    assert_eq!(code, 0, "{err}");
    assert!(!err.contains("no es el dueño"), "{err}");
    assert!(out.contains(ID), "{out}");
}

#[test]
fn reubicar_con_root_gestion_encuentra_el_lanzamiento() {
    let m = Mundo::nuevo();
    main_avanza(&m, "otro.txt");
    m.entregar("delivered");
    let gestion = m.root.parent().unwrap().to_string_lossy().to_string();
    let (code, _, err) = relay(
        &["reubicar", &gestion, "--pedido", ID, "--completo"],
        "PM-a",
        Some(&gestion),
    );
    assert_eq!(code, 0, "{err}");
    assert!(!err.contains("sin lanzamiento"), "{err}");
}

#[test]
fn root_que_no_es_buzon_falla_nombrando_la_ruta() {
    let tmp = tempfile::tempdir().unwrap();
    let fuera = tmp.path().join("fuera");
    std::fs::create_dir_all(&fuera).unwrap();
    let r = fuera.to_string_lossy().to_string();
    // Gestion con `inbox/` que no es buzón: tampoco vale.
    let gestion = tmp.path().join("gestion");
    std::fs::create_dir_all(gestion.join("inbox")).unwrap();
    let g = gestion.to_string_lossy().to_string();
    for (args, ruta) in [
        (vec!["revisar", "T-1", "ok", "--root", &r], &r),
        (vec!["reubicar", &r, "--pedido", "T-1"], &r),
        (vec!["revisar", "T-1", "ok", "--root", &g], &g),
    ] {
        let (code, _, err) = relay(&args, "PM-a", None);
        assert_eq!(code, 2, "{args:?} {err}");
        assert!(err.contains("no es un buzón de agent-relay"), "{err}");
        assert!(err.contains(ruta.as_str()), "{args:?} {err}");
    }
}
