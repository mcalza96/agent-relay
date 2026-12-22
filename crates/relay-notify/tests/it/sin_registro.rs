//! RUST-93B2-HOJAS: parity of `messaging.unregistered.sin_registro`.
//!
//! Same fixture as the Python capture (`hojas_paridad.json`): a registered
//! gestion, a paused one and a free one with old unread mail. Only the free
//! one flags, with the same wording. Nothing touches real data.
#![allow(clippy::expect_used)]

use relay_config::registro::Registro;
use relay_notify::sin_registro::sin_registro;

fn tempdir(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(name)
        .tempdir()
        .expect("test tempdir")
}

fn escribir(ruta: &std::path::Path, texto: &str) {
    std::fs::create_dir_all(ruta.parent().expect("parent")).expect("dirs");
    std::fs::write(ruta, texto).expect("fixture");
}

/// Python `hoy`: 2026-12-09 12:00 +0000, as epoch.
fn hoy() -> f64 {
    relay_notify::mailbox::seconds("2026-12-09 12:00 +0000").expect("hoy") as f64
}

#[test]
fn paridad_sin_registro() {
    let dir = tempdir("hojas-sin-registro-");
    let base = dir.path();
    let raiz = base.join("todas");
    std::fs::create_dir_all(&raiz).expect("raiz");
    // Registered and paused gestiones from the registry file.
    let casa = base.join("casa");
    std::fs::create_dir_all(&casa).expect("casa");
    let reg = raiz.join("reg");
    let paus = raiz.join("paus");
    let libre = raiz.join("libre");
    std::fs::write(
        casa.join("proyectos.toml"),
        format!(
            "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n[[pausado]]\ngestion = '{}'\n",
            base.join("repo-reg").display(),
            reg.display(),
            paus.display()
        ),
    )
    .expect("registro");
    for g in [&reg, &paus, &libre] {
        escribir(&g.join(".sesiones/carga.jsonl"), "{}\n");
    }
    // Old unread in registered (excluded), paused (excluded) and free (flags).
    for (g, hora) in [
        (&reg, "2026-12-08 10:00 -0000"),
        (&paus, "2026-12-08 10:00 -0000"),
        (&libre, "2026-12-08 10:00 -0000"),
    ] {
        escribir(
            &g.join("inbox/PM-a.md"),
            &format!(
                "# Inbox of PM-a\n\n| Id | From | Sent | Message | Read |\n|---|---|---|---|---|\n\
                 | M-1 | PM-x | {hora} | [aviso] hola | unread |\n"
            ),
        );
    }
    // Fresh unread in the free gestion does not flag on its own.
    escribir(
        &libre.join("inbox/PM-b.md"),
        "# Inbox of PM-b\n\n| Id | From | Sent | Message | Read |\n|---|---|---|---|---|\n\
         | M-1 | PM-x | 2026-12-09 12:00 +0000 | [aviso] nuevo | unread |\n",
    );
    let registro: Registro =
        relay_config::registro::leer_registro(&casa.join("proyectos.toml")).expect("registro");
    let flags = sin_registro(hoy(), &raiz, &registro);
    assert_eq!(flags.len(), 1, "only the free gestion flags: {flags:?}");
    assert!(
        flags[0].starts_with(&format!("sin registro: {}: ", libre.display())),
        "same shape as Python: {}",
        flags[0]
    );
    assert!(
        flags[0].contains("correo sin leer hace 26 h"),
        "same age: {}",
        flags[0]
    );
    assert!(
        flags[0].contains(&format!(
            "repo = \"{}\" gestion = \"{}\"",
            libre.display(),
            libre.display()
        )),
        "no repo declares it: {}",
        flags[0]
    );
    let redact = |flags: Vec<String>| {
        flags
            .join("\n")
            .replace(&base.display().to_string(), "<TMP>")
            // Path separators are the platform spelling (`\` on Windows);
            // normalize them so the snapshot compares content, not spelling.
            .replace('\\', "/")
    };
    insta::assert_snapshot!("sin_registro_solo_libre", redact(flags));
}
