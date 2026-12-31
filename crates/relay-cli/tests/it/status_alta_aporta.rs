//! DICE-RESULTADO: `status alta` warns, without refusing, when the epic
//! has `## Resultados` and the ticket names none (`**Aporta a:**`
//! absent), names one that does not exist, or names one that already
//! `cumple`; it stays silent for an existing, not-yet-cumple id. The
//! row is created in every warning case. End to end over the binary.
#![allow(clippy::expect_used)]

use std::path::PathBuf;

/// Gestion whose epic carries a synthetic `## Resultados` table (invented
/// ids/text): SINT-R1 already `cumple`, SINT-R2 does not yet.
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
    std::fs::write(
        epica.join("EPIC.md"),
        "# Épica sintética\n\n## Resultados\n\n\
         | Id | Resultado | Estado | Evidencia |\n\
         |---|---|---|---|\n\
         | SINT-R1 | Condición sintética que ya cumple | cumple | informe sintético |\n\
         | SINT-R2 | Condición sintética pendiente | no cumple | — |\n\
         | SINT-R3 | Condición sintética descartada | retirado | motivo sintético del descarte |\n",
    )
    .expect("EPIC.md");
    let cuerpos: &[(&str, &str)] = &[
        ("SIN-APORTA", "# SIN-APORTA\n"),
        ("APORTA-FALTA", "# APORTA-FALTA\n\n**Aporta a:** SINT-R9\n"),
        (
            "APORTA-CUMPLE",
            "# APORTA-CUMPLE\n\n**Aporta a:** SINT-R1\n",
        ),
        ("APORTA-OK", "# APORTA-OK\n\n**Aporta a:** SINT-R2\n"),
        ("APORTA-RETI", "# APORTA-RETI\n\n**Aporta a:** SINT-R3\n"),
    ];
    for (t, cuerpo) in cuerpos {
        std::fs::write(epica.join("tickets").join(format!("{t}.md")), cuerpo).expect("ticket");
    }
    let status = "# STATUS · epic-ejemplo\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n";
    std::fs::write(epica.join("STATUS.md"), status).expect("STATUS.md");
    (tmp, g)
}

fn alta(g: &std::path::Path, ticket: &str) -> std::process::Output {
    let g = g.to_string_lossy().into_owned();
    relay_core::testkit::bin::relay!()
        .args([
            "status",
            "alta",
            &g,
            ticket,
            "--titulo",
            "Algo",
            "--pm",
            "PM-calidad",
        ])
        .output()
        .expect("el binario relay corre")
}

fn hay_fila(g: &std::path::Path, ticket: &str) -> bool {
    let texto = std::fs::read_to_string(g.join("epic-ejemplo").join("STATUS.md")).expect("lee");
    texto.lines().any(|l| l.contains(&format!("| {ticket} ")))
}

fn salida_texto(salida: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&salida.stdout),
        String::from_utf8_lossy(&salida.stderr)
    )
}

#[test]
fn alta_sin_aporta_avisa_y_crea_la_fila() {
    let (_tmp, g) = gestion();
    let salida = alta(&g, "SIN-APORTA");
    let texto = salida_texto(&salida);
    assert_eq!(salida.status.code(), Some(0), "sin rechazar: {texto}");
    assert!(hay_fila(&g, "SIN-APORTA"), "la fila se crea igual: {texto}");
    assert!(
        texto.contains("no nombra ninguno"),
        "avisa que no nombra ningún resultado: {texto}"
    );
}

#[test]
fn alta_con_aporta_inexistente_avisa_y_crea_la_fila() {
    let (_tmp, g) = gestion();
    let salida = alta(&g, "APORTA-FALTA");
    let texto = salida_texto(&salida);
    assert_eq!(salida.status.code(), Some(0), "sin rechazar: {texto}");
    assert!(
        hay_fila(&g, "APORTA-FALTA"),
        "la fila se crea igual: {texto}"
    );
    assert!(
        texto.contains("SINT-R9 no existe"),
        "avisa el id que no existe: {texto}"
    );
}

#[test]
fn alta_con_aporta_que_ya_cumple_avisa_y_crea_la_fila() {
    let (_tmp, g) = gestion();
    let salida = alta(&g, "APORTA-CUMPLE");
    let texto = salida_texto(&salida);
    assert_eq!(salida.status.code(), Some(0), "sin rechazar: {texto}");
    assert!(
        hay_fila(&g, "APORTA-CUMPLE"),
        "la fila se crea igual: {texto}"
    );
    assert!(
        texto.contains("SINT-R1 ya cumple"),
        "avisa el resultado que ya cumple: {texto}"
    );
}

/// Gestion whose only epic result is `retirado` (invented id/text).
fn gestion_solo_retirados() -> (tempfile::TempDir, PathBuf) {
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
    std::fs::write(
        epica.join("EPIC.md"),
        "# Épica sintética\n\n## Resultados\n\n\
         | Id | Resultado | Estado | Evidencia |\n\
         |---|---|---|---|\n\
         | SINT-R3 | Condición sintética descartada | retirado | motivo sintético del descarte |\n",
    )
    .expect("EPIC.md");
    std::fs::write(
        epica.join("tickets").join("SIN-APORTA.md"),
        "# SIN-APORTA\n",
    )
    .expect("ticket");
    let status = "# STATUS · epic-ejemplo\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n";
    std::fs::write(epica.join("STATUS.md"), status).expect("STATUS.md");
    (tmp, g)
}

#[test]
fn alta_con_aporta_retirado_avisa_y_crea_la_fila() {
    let (_tmp, g) = gestion();
    let salida = alta(&g, "APORTA-RETI");
    let texto = salida_texto(&salida);
    assert_eq!(salida.status.code(), Some(0), "sin rechazar: {texto}");
    assert!(
        hay_fila(&g, "APORTA-RETI"),
        "la fila se crea igual: {texto}"
    );
    assert!(
        texto.contains("SINT-R3") && texto.contains("retirado"),
        "avisa el resultado retirado: {texto}"
    );
}

#[test]
fn alta_sin_aporta_con_todos_retirados_no_avisa_que_no_nombra_ninguno() {
    let (_tmp, g) = gestion_solo_retirados();
    let salida = alta(&g, "SIN-APORTA");
    let texto = salida_texto(&salida);
    assert_eq!(salida.status.code(), Some(0), "sin rechazar: {texto}");
    assert!(hay_fila(&g, "SIN-APORTA"), "la fila se crea igual: {texto}");
    assert!(
        !texto.contains("no nombra ninguno"),
        "no avisa que el ticket no nombra ninguno: {texto}"
    );
    assert!(
        !texto.contains("aviso:"),
        "sin resultados vigentes no hay aviso de resultados: {texto}"
    );
}

#[test]
fn alta_con_aporta_existente_que_no_cumple_no_avisa() {
    let (_tmp, g) = gestion();
    let salida = alta(&g, "APORTA-OK");
    let texto = salida_texto(&salida);
    assert_eq!(salida.status.code(), Some(0), "rc 0: {texto}");
    assert!(hay_fila(&g, "APORTA-OK"), "la fila se crea: {texto}");
    assert!(
        !texto.contains("aviso:"),
        "un id que existe y no cumple no avisa: {texto}"
    );
}
