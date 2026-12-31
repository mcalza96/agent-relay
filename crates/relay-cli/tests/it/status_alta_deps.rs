//! ALTA-DEPS-DEL-CUERPO: `status alta` reads the body's `**Depends on:**`
//! (or `**Deps:**`) when no `--depende`/`--deps` is given, refuses a
//! different explicit list naming both, and leaves a ticket without
//! that line exactly as before. End to end over the built binary.
#![allow(clippy::expect_used)]

use std::path::PathBuf;

fn gestion() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let g = tmp.path().join("gestion");
    let epica = g.join("epic-ejemplo");
    std::fs::create_dir_all(epica.join("tickets")).expect("tickets");
    std::fs::create_dir_all(g.join("inbox")).expect("inbox");
    std::fs::write(g.join("inbox").join("PM-calidad.md"), "").expect("buzon");
    std::fs::create_dir_all(g.join(".agent-relay")).expect("config dir");
    std::fs::write(
        g.join(".agent-relay").join("proyecto.toml"),
        "[roles.pm-calidad]\nbuzon = \"PM-calidad\"\n",
    )
    .expect("proyecto.toml");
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
    relay_core::testkit::bin::relay!()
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

    let salida = relay_core::testkit::bin::relay!()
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

fn corre_con_buzon(g: &std::path::Path, args: &[&str]) -> std::process::Output {
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.args(args).env("AGENT_RELAY_BUZON", "PM-calidad");
    for var in ["PM_LINE", "AGENT_RELAY_GESTION", "GESTION"] {
        cmd.env_remove(var);
    }
    let _ = g;
    cmd.output().expect("el binario relay corre")
}

fn alta_con_buzon(g: &std::path::Path, ticket: &str) -> std::process::Output {
    let g_txt = g.to_string_lossy().into_owned();
    corre_con_buzon(
        g,
        &[
            "status",
            "alta",
            &g_txt,
            ticket,
            "--titulo",
            "Algo",
            "--pm",
            "PM-calidad",
        ],
    )
}

#[test]
fn alta_con_reglas_ticket_sin_ver_imprime_no_escribe_y_a_la_segunda_pasa() {
    let (_tmp, g) = gestion();
    let proyecto_con = |extra_ticket: Option<&str>| {
        let nueva = match extra_ticket {
            Some(fila) => format!("{fila}\n"),
            None => String::new(),
        };
        format!(
            "# Focus of project DEMO\n\n**Level:** project\n**State:** active\n\n## Objective\n\n> objetivo del proyecto\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | When | Status |\n|---|---|---|---|---|---|---|---|\n| D-1 | objective | project | objetivo del proyecto | 2026-12-09 | — |  | in force |\n| D-70 | constraint | project | regla de ticket del proyecto ZZZ | 2026-12-10 | — | ticket | in force |\n{nueva}"
        )
    };
    std::fs::create_dir_all(g.join(".agent-relay")).expect(".agent-relay");
    std::fs::create_dir_all(g.join("focus")).expect("focus");
    std::fs::write(
        g.join(".agent-relay").join("local.toml"),
        format!("gestion = '{}'\n", g.display()),
    )
    .expect("local.toml");
    std::fs::write(g.join("focus").join("PROJECT.md"), proyecto_con(None)).expect("PROJECT.md");

    // Primera vez: imprime las reglas, no escribe la fila, sale con 1.
    let salida = alta_con_buzon(&g, "NUEVO-A");
    let stdout = String::from_utf8_lossy(&salida.stdout).into_owned();
    assert_eq!(salida.status.code(), Some(1), "rc 1 al mostrar: {stdout}");
    let stderr = String::from_utf8_lossy(&salida.stderr).into_owned();
    assert!(
        stderr.contains("NUEVO-A: no se creó la fila")
            && stderr.contains("repite el mismo comando"),
        "dice que no escribió y cómo seguir:\n{stderr}"
    );
    assert!(
        stdout.contains("- D-70 (project): regla de ticket del proyecto ZZZ"),
        "imprime la regla ticket entera:\n{stdout}"
    );
    assert_eq!(
        depende_de(&g, "NUEVO-A"),
        None,
        "no escribió la fila en el primer intento"
    );

    // Repetir el mismo comando pasa y crea la fila.
    let salida = alta_con_buzon(&g, "NUEVO-A");
    assert_eq!(
        salida.status.code(),
        Some(0),
        "a la segunda pasa: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
    assert!(depende_de(&g, "NUEVO-A").is_some(), "la fila quedó creada");

    // `relay ancla` borra la marca: el siguiente alta las vuelve a mostrar.
    let g_txt = g.to_string_lossy().into_owned();
    let salida = corre_con_buzon(&g, &["ancla", &g_txt]);
    assert_eq!(
        salida.status.code(),
        Some(0),
        "ancla sale 0: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
    let salida = alta_con_buzon(&g, "NUEVO-B");
    let stdout = String::from_utf8_lossy(&salida.stdout).into_owned();
    assert_eq!(salida.status.code(), Some(1), "tras ancla vuelve a rc 1");
    assert!(
        stdout.contains("regla de ticket del proyecto ZZZ"),
        "las vuelve a imprimir:\n{stdout}"
    );
    assert_eq!(depende_de(&g, "NUEVO-B"), None, "tampoco escribió fila");
    let salida = alta_con_buzon(&g, "NUEVO-B");
    assert_eq!(salida.status.code(), Some(0), "y a la segunda pasa");

    // Una regla ticket nueva cambia la huella y se vuelven a mostrar.
    std::fs::write(
        g.join("focus").join("PROJECT.md"),
        proyecto_con(Some(
            "| D-74 | decision | project | regla de ticket nueva ZZZ | 2026-12-12 | — | ticket | in force |",
        )),
    )
    .expect("PROJECT.md con la regla nueva");
    let salida = alta_con_buzon(&g, "NUEVO-C");
    let stdout = String::from_utf8_lossy(&salida.stdout).into_owned();
    assert_eq!(
        salida.status.code(),
        Some(1),
        "con regla nueva vuelve a rc 1"
    );
    assert!(
        stdout.contains("regla de ticket nueva ZZZ"),
        "imprime también la nueva:\n{stdout}"
    );
    assert_eq!(depende_de(&g, "NUEVO-C"), None, "sigue sin escribir");
    let salida = alta_con_buzon(&g, "NUEVO-C");
    assert_eq!(salida.status.code(), Some(0), "y a la segunda pasa");
}

#[test]
fn ancla_desde_la_app_sin_buzon_rearma_el_alta_de_la_gestion() {
    // The app and the gestion are different folders with their own config:
    // only the gestion declares the PO mailbox, and the environment names
    // none. `relay ancla <app>` must clear the marker `alta` reads.
    let (_tmp, g) = gestion();
    let app_tmp = tempfile::tempdir().expect("carpeta de la app");
    let app = app_tmp.path();
    std::fs::create_dir_all(app.join(".agent-relay")).expect(".agent-relay de la app");
    std::fs::write(
        app.join(".agent-relay").join("local.toml"),
        format!("gestion = '{}'\n", g.display()),
    )
    .expect("local.toml de la app");
    std::fs::write(
        app.join(".agent-relay").join("proyecto.toml"),
        "[roles.po]\nharness = \"claude\"\n",
    )
    .expect("proyecto.toml de la app, con PO y sin buzón");
    std::fs::create_dir_all(g.join(".agent-relay")).expect(".agent-relay de la gestión");
    std::fs::write(
        g.join(".agent-relay").join("proyecto.toml"),
        "[roles.po]\nbuzon = \"claude\"\n[roles.pm-calidad]\nbuzon = \"PM-calidad\"\n",
    )
    .expect("proyecto.toml de la gestión");
    std::fs::create_dir_all(g.join("focus")).expect("focus");
    std::fs::write(
        g.join("focus").join("PROJECT.md"),
        "# Focus of project DEMO\n\n**Level:** project\n**State:** active\n\n## Objective\n\n> objetivo\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | When | Status |\n|---|---|---|---|---|---|---|---|\n| D-70 | constraint | project | regla de ticket ZZZ | 2026-12-10 | — | ticket | in force |\n",
    )
    .expect("PROJECT.md");

    let primera = alta(&g, "NUEVO-A", &[]);
    assert_eq!(primera.status.code(), Some(1), "muestra las reglas");
    let segunda = alta(&g, "NUEVO-A", &[]);
    assert_eq!(segunda.status.code(), Some(0), "a la segunda pasa");

    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.arg("ancla").arg(app);
    for var in [
        "AGENT_RELAY_BUZON",
        "PM_LINE",
        "AGENT_RELAY_GESTION",
        "GESTION",
    ] {
        cmd.env_remove(var);
    }
    let salida = cmd.output().expect("relay ancla corre");
    assert_eq!(
        salida.status.code(),
        Some(0),
        "ancla sale 0: {}",
        String::from_utf8_lossy(&salida.stderr)
    );

    let tercera = alta(&g, "NUEVO-B", &[]);
    assert_eq!(
        tercera.status.code(),
        Some(1),
        "tras `relay ancla` desde la app las reglas vuelven a salir"
    );
}
