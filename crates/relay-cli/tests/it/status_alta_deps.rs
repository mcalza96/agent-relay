//! ALTA-DEPS-DEL-CUERPO: `status alta` reads the body's `**Depends on:**`
//! (or `**Deps:**`) when no `--depende`/`--deps` is given, refuses a
//! different explicit list naming both, and leaves a ticket without
//! that line exactly as before. End to end over the built binary.
#![allow(clippy::expect_used)]

use std::path::PathBuf;
use std::process::Command;

fn binario() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

fn gestion() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let g = tmp.path().join("gestion");
    let epica = g.join("epic-ejemplo");
    std::fs::create_dir_all(epica.join("tickets")).expect("tickets");
    std::fs::create_dir_all(g.join("inbox")).expect("inbox");
    std::fs::write(g.join("inbox").join("PM-calidad.md"), "").expect("buzon");
    let cuerpos: &[(&str, &str)] = &[
        ("EXISTE-1", "# EXISTE-1\n"),
        ("EXISTE-2", "# EXISTE-2\n"),
        ("NUEVO-A", "# NUEVO-A\n\n**Depends on:** EXISTE-1\n"),
        ("NUEVO-B", "# NUEVO-B\n\n**Depends on:** EXISTE-1\n"),
        ("NUEVO-C", "# NUEVO-C\n"),
        ("NUEVO-D", "# NUEVO-D\n\n**Deps:** EXISTE-2\n"),
        ("NUEVO-E", "# NUEVO-E\n\n**Depends on:** EXISTE-1\n"),
    ];
    for (t, cuerpo) in cuerpos {
        std::fs::write(epica.join("tickets").join(format!("{t}.md")), cuerpo).expect("ticket");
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
    Command::new(binario())
        .args(&args)
        .output()
        .expect("el binario relay corre")
}

fn alta(g: &std::path::Path, ticket: &str, extra: &[&str]) -> std::process::Output {
    let mut resto = vec!["alta", ticket, "--titulo", "Algo", "--pm", "PM-calidad"];
    resto.extend(extra.iter().copied());
    relay(g, &resto)
}

fn depende_de(g: &std::path::Path, ticket: &str) -> Option<String> {
    let texto = std::fs::read_to_string(g.join("epic-ejemplo").join("STATUS.md")).expect("lee");
    texto
        .lines()
        .find(|l| l.contains(&format!("| {ticket} ")))
        .map(|l| l.split('|').nth(3).unwrap_or("").trim().to_string())
}

#[test]
fn alta_sin_flag_copia_depends_on_del_cuerpo_y_lanzables_espera() {
    let (_tmp, g) = gestion();
    let salida = alta(&g, "NUEVO-A", &[]);
    assert_eq!(
        salida.status.code(),
        Some(0),
        "rc 0: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
    let stdout = String::from_utf8_lossy(&salida.stdout).into_owned();
    assert!(
        stdout.contains("EXISTE-1"),
        "imprime las copiadas: {stdout}"
    );
    assert!(
        stdout.contains("cuerpo"),
        "dice que son del cuerpo: {stdout}"
    );
    assert_eq!(
        depende_de(&g, "NUEVO-A").as_deref(),
        Some("EXISTE-1"),
        "la columna Depends on queda con la del cuerpo"
    );

    let salida = Command::new(binario())
        .args(["lanzables", "--json", "--gestion"])
        .arg(&g)
        .output()
        .expect("el binario relay corre");
    assert_eq!(
        salida.status.code(),
        Some(0),
        "lanzables rc 0: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
    let respuesta: serde_json::Value =
        serde_json::from_slice(&salida.stdout).expect("el stdout es JSON");
    let filas = respuesta
        .get("filas")
        .and_then(|v| v.as_array())
        .expect("trae filas");
    let motivo = filas
        .iter()
        .find(|f| f.get("ticket").and_then(|v| v.as_str()) == Some("NUEVO-A"))
        .expect("NUEVO-A entre las filas")
        .get("motivo")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    assert_eq!(
        motivo, "dependencia abierta: EXISTE-1",
        "lanzables espera a EXISTE-1"
    );
}

#[test]
fn alta_con_flag_distinta_al_cuerpo_rechaza_nombrando_ambas() {
    for flag in ["--depende", "--deps"] {
        let (_tmp, g) = gestion();
        let salida = alta(&g, "NUEVO-B", &[flag, "EXISTE-2"]);
        assert_eq!(salida.status.code(), Some(2), "{flag}: rc 2");
        let error = String::from_utf8_lossy(&salida.stderr).into_owned();
        assert!(
            error.contains("EXISTE-1"),
            "{flag}: nombra la lista del cuerpo: {error}"
        );
        assert!(
            error.contains("EXISTE-2"),
            "{flag}: nombra la lista del argumento: {error}"
        );
        assert!(error.contains("cuerpo"), "{flag}: dice cuerpo: {error}");
        assert!(depende_de(&g, "NUEVO-B").is_none(), "{flag}: no deja fila");
    }
}

#[test]
fn alta_con_flag_igual_al_cuerpo_pasa() {
    let (_tmp, g) = gestion();
    let salida = alta(&g, "NUEVO-E", &["--depende", "EXISTE-1"]);
    assert_eq!(
        salida.status.code(),
        Some(0),
        "rc 0: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
    assert_eq!(depende_de(&g, "NUEVO-E").as_deref(), Some("EXISTE-1"));
}

#[test]
fn alta_con_deps_del_cuerpo_copia_esa_lista() {
    let (_tmp, g) = gestion();
    let salida = alta(&g, "NUEVO-D", &[]);
    assert_eq!(
        salida.status.code(),
        Some(0),
        "rc 0: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
    assert_eq!(depende_de(&g, "NUEVO-D").as_deref(), Some("EXISTE-2"));
}

#[test]
fn alta_sin_linea_de_dependencias_se_comporta_como_hoy() {
    let (_tmp, g) = gestion();
    let salida = alta(&g, "NUEVO-C", &[]);
    assert_eq!(
        salida.status.code(),
        Some(0),
        "rc 0: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
    assert_eq!(
        depende_de(&g, "NUEVO-C").as_deref(),
        Some("—"),
        "sin línea en el cuerpo, la columna queda en —"
    );
}
