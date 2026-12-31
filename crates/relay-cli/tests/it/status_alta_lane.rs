//! CON-3: `status alta`/`reasignar` refuse a lane mailbox that no declared
//! role uses, because the wake path only wakes declared mailboxes
//! (`es_pm`): an undeclared lane orphans the ticket silently. A declared
//! mailbox needs no folder or file yet — the mailbox/session is created
//! later — so existence is never required, only declaration in
//! `.agent-relay/proyecto.toml`. End to end over the built binary, in a
//! temporary gestion.
#![allow(clippy::expect_used)]

use std::path::PathBuf;

/// Gestion temporal sin `proyecto.toml` salvo que `declarar` escriba uno
/// en la propia gestión declarando el rol `pm-calidad` → `PM-calidad`.
/// Sin carpeta de buzón: ni `inbox/PM-calidad.md` ni directorio alguno.
fn escenario(declarar: bool) -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let g = tmp.path().join("gestion");
    let epica = g.join("epic-ejemplo");
    std::fs::create_dir_all(epica.join("tickets")).expect("tickets");
    for t in ["EXISTE-1", "NUEVO-A", "NUEVO-B", "NUEVO-C"] {
        std::fs::write(
            epica.join("tickets").join(format!("{t}.md")),
            format!("# {t}\n"),
        )
        .expect("ticket");
    }
    let status = "# STATUS · epic-ejemplo\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n| EXISTE-1 Titulo uno | PO | — | pending 2026-01-01 | — | epic-ejemplo/tickets/EXISTE-1.md | 2026-01-01 10:00 +0000 |\n";
    std::fs::write(epica.join("STATUS.md"), status).expect("STATUS.md");
    if declarar {
        let dir = g.join(".agent-relay");
        std::fs::create_dir_all(&dir).expect("config dir");
        std::fs::write(
            dir.join("proyecto.toml"),
            "[roles.pm-calidad]\nbuzon = \"PM-calidad\"\n",
        )
        .expect("proyecto.toml");
    }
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

fn lane_de(g: &std::path::Path, ticket: &str) -> Option<String> {
    let texto = std::fs::read_to_string(g.join("epic-ejemplo").join("STATUS.md")).expect("lee");
    texto
        .lines()
        .find(|l| l.contains(&format!("| {ticket} ")))
        .map(|l| l.split('|').nth(2).unwrap_or("").trim().to_string())
}

fn stderr(salida: &std::process::Output) -> String {
    String::from_utf8_lossy(&salida.stderr).into_owned()
}

#[test]
fn alta_a_buzon_no_declarado_rechaza_sin_dejar_fila() {
    let (_tmp, g) = escenario(false);
    let salida = relay(
        &g,
        &["alta", "NUEVO-A", "--titulo", "Algo", "--pm", "PM-fantasma"],
    );
    assert_eq!(salida.status.code(), Some(2), "rc 2: {salida:?}");
    let error = stderr(&salida);
    assert!(error.contains("PM-fantasma"), "nombra el buzón: {error}");
    assert!(
        error.contains("proyecto.toml"),
        "dice dónde declararlo: {error}"
    );
    assert!(lane_de(&g, "NUEVO-A").is_none(), "no deja fila huérfana");
}

#[test]
fn alta_a_buzon_declarado_sin_carpeta_acepta() {
    // El buzón declarado no tiene carpeta ni fichero todavía: la sesión
    // se crea después (wake/registrar) y el alta no debe exigirla.
    let (_tmp, g) = escenario(true);
    assert!(
        !g.join("inbox").join("PM-calidad.md").exists(),
        "sin buzón en disco"
    );
    let salida = relay(
        &g,
        &["alta", "NUEVO-B", "--titulo", "Algo", "--pm", "PM-calidad"],
    );
    assert_eq!(salida.status.code(), Some(0), "rc 0: {}", stderr(&salida));
    assert_eq!(
        lane_de(&g, "NUEVO-B").as_deref(),
        Some("PM-calidad"),
        "fila con la lane declarada"
    );
}

#[test]
fn alta_al_po_por_defecto_acepta_sin_config() {
    let (_tmp, g) = escenario(false);
    let salida = relay(&g, &["alta", "NUEVO-C", "--titulo", "Algo", "--pm", "PO"]);
    assert_eq!(salida.status.code(), Some(0), "rc 0: {}", stderr(&salida));
    assert_eq!(lane_de(&g, "NUEVO-C").as_deref(), Some("PO"));
}

#[test]
fn reasignar_a_no_declarado_rechaza_y_deja_la_lane() {
    let (_tmp, g) = escenario(true);
    let salida = relay(&g, &["reasignar", "EXISTE-1", "PM-fantasma"]);
    assert_eq!(salida.status.code(), Some(2), "rc 2: {salida:?}");
    let error = stderr(&salida);
    assert!(error.contains("PM-fantasma"), "nombra el buzón: {error}");
    assert_eq!(
        lane_de(&g, "EXISTE-1").as_deref(),
        Some("PO"),
        "lane intacta tras el rechazo"
    );
    let salida = relay(&g, &["reasignar", "EXISTE-1", "PM-calidad"]);
    assert_eq!(
        salida.status.code(),
        Some(0),
        "reasignar a declarado: 0: {}",
        stderr(&salida)
    );
    assert_eq!(lane_de(&g, "EXISTE-1").as_deref(), Some("PM-calidad"));
}
