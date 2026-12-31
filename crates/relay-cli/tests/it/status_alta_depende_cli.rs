//! FLUJO-DEPENDE-FANTASMA: `status alta --depende` validates like `depende`.
//!
//! End to end over the built binary (one test per criterion): a ghost dep
//! is refused naming the ID, an existing dep lands exactly as a later
//! `depende` would write it, and `depende` to a ghost still refuses.
#![allow(clippy::expect_used)]

use std::path::PathBuf;

fn gestion() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let g = tmp.path().join("gestion");
    let epica = g.join("epic-ejemplo");
    std::fs::create_dir_all(epica.join("tickets")).expect("tickets");
    std::fs::create_dir_all(g.join(".agent-relay")).expect("config dir");
    std::fs::write(
        g.join(".agent-relay").join("proyecto.toml"),
        "[roles.pm-calidad]\nbuzon = \"PM-calidad\"\n",
    )
    .expect("proyecto.toml");
    for t in ["EXISTE-1", "EXISTE-2", "NUEVO-A", "NUEVO-B", "NUEVO-C"] {
        std::fs::write(
            epica.join("tickets").join(format!("{t}.md")),
            format!("# {t}\n"),
        )
        .expect("ticket");
    }
    let status = "# STATUS · epic-ejemplo\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n| EXISTE-1 Titulo uno | PM-calidad | — | pending 2026-01-01 | — | epic-ejemplo/tickets/EXISTE-1.md | 2026-01-01 10:00 +0000 |\n| EXISTE-2 Titulo dos | PM-calidad | — | pending 2026-01-01 | — | epic-ejemplo/tickets/EXISTE-2.md | 2026-01-01 10:00 +0000 |\n";
    std::fs::write(epica.join("STATUS.md"), status).expect("STATUS.md");
    (tmp, g)
}

fn relay(g: &std::path::Path, resto: &[&str]) -> std::process::Output {
    let g = g.to_string_lossy().into_owned();
    let mut args = vec!["status"];
    args.extend(resto.iter().take(1).copied());
    args.push(&g);
    args.extend(resto.iter().skip(1).copied());
    relay_core::testkit::bin::relay!()
        .args(&args)
        .output()
        .expect("el binario relay corre")
}

fn depende_de(g: &std::path::Path, ticket: &str) -> Option<String> {
    let texto = std::fs::read_to_string(g.join("epic-ejemplo").join("STATUS.md")).expect("lee");
    texto
        .lines()
        .find(|l| l.contains(&format!("| {ticket} ")))
        .map(|l| l.split('|').nth(3).unwrap_or("").trim().to_string())
}

#[test]
fn alta_con_depende_fantasma_rechaza_nombrando_el_id() {
    let (_tmp, g) = gestion();
    let salida = relay(
        &g,
        &[
            "alta",
            "NUEVO-A",
            "--titulo",
            "Algo",
            "--pm",
            "PM-calidad",
            "--depende",
            "FANTASMA-1",
        ],
    );
    assert_eq!(salida.status.code(), Some(2), "rc 2");
    let error = String::from_utf8_lossy(&salida.stderr).into_owned();
    assert!(error.contains("FANTASMA-1"), "nombra el fantasma: {error}");
    assert!(error.contains("inexistente"), "dice inexistente: {error}");
    assert!(depende_de(&g, "NUEVO-A").is_none(), "no deja fila");
}

#[test]
fn alta_con_depende_existente_igual_que_depende_posterior() {
    let (_tmp, g) = gestion();
    let salida = relay(
        &g,
        &[
            "alta",
            "NUEVO-B",
            "--titulo",
            "Algo",
            "--pm",
            "PM-calidad",
            "--depende",
            "EXISTE-1, EXISTE-2",
        ],
    );
    assert_eq!(
        salida.status.code(),
        Some(0),
        "rc 0: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
    let salida = relay(
        &g,
        &["alta", "NUEVO-C", "--titulo", "Otro", "--pm", "PM-calidad"],
    );
    assert_eq!(salida.status.code(), Some(0), "alta sin depende: 0");
    let salida = relay(&g, &["depende", "NUEVO-C", "EXISTE-1, EXISTE-2"]);
    assert_eq!(salida.status.code(), Some(0), "depende posterior: 0");
    assert_eq!(
        depende_de(&g, "NUEVO-B"),
        depende_de(&g, "NUEVO-C"),
        "la fila de alta queda igual que con depende()"
    );
    assert_eq!(
        depende_de(&g, "NUEVO-B").as_deref(),
        Some("EXISTE-1,EXISTE-2"),
        "normalizada como depende()"
    );
}

#[test]
fn depende_a_fantasma_sigue_rechazando() {
    let (_tmp, g) = gestion();
    let salida = relay(&g, &["depende", "EXISTE-1", "FANTASMA-9"]);
    assert_eq!(salida.status.code(), Some(2), "rc 2");
    let error = String::from_utf8_lossy(&salida.stderr).into_owned();
    assert!(error.contains("FANTASMA-9"), "nombra el fantasma: {error}");
    assert!(error.contains("inexistente"), "dice inexistente: {error}");
    assert_eq!(
        depende_de(&g, "EXISTE-1").as_deref(),
        Some("—"),
        "fila intacta"
    );
}

/// `status <writer> --help` is the single dispatch's help (exit 0);
/// a writer with too few args prints usage (exit 2) instead of panicking
/// on an out-of-range slice.
#[test]
fn writers_with_help_or_missing_args_print_usage_without_panicking() {
    for sub in ["alta", "marcar", "reactivar", "depende", "reasignar"] {
        // --help: help on stdout, exit 0, no execution.
        let mut args = vec!["status", sub, "--help"];
        let out = relay_core::testkit::bin::relay!()
            .args(&args)
            .output()
            .expect("relay status");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(0), "{args:?}: {stdout}");
        assert!(stdout.contains("Usage:"), "{args:?} without help: {stdout}");
        // Missing/invalid writer args: usage on stderr, exit 2.
        for resto in [vec![], vec!["/no/such/gestion"]] {
            args = vec!["status", sub];
            args.extend(resto.iter().copied());
            let out = relay_core::testkit::bin::relay!()
                .args(&args)
                .output()
                .expect("relay status");
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(!err.contains("panicked"), "{args:?} panicked: {err}");
            assert_eq!(out.status.code(), Some(2), "{args:?}: {err}");
            assert!(err.contains("uso"), "{args:?} without usage: {err}");
        }
    }
}
