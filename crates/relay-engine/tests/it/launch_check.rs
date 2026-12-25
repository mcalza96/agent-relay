//! RUST-60: `request.check_launch`, the launch checks of `prepare`
//! (replaces `test_ejec_lf.py` and `test_lanzar_dependencias.py`).

#![allow(clippy::unwrap_used)]

use relay_engine::launch_check::{
    check_launch, cites_exception, falta_fila, rechazo_de_pedido, ticket_of,
};
use std::path::Path;

const HEAD: &str =
    "# STATUS\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
                    |---|---|---|---|---|---|---|\n";

fn gestion(rows: &[(&str, &str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let epic = dir.path().join("epic-x");
    std::fs::create_dir_all(&epic).unwrap();
    let mut text = HEAD.to_string();
    for (t, dep, state) in rows {
        text.push_str(&format!(
            "| {t} | pm/x | {dep} | {state} | dev | rep | 2026-11-23 |\n"
        ));
    }
    std::fs::write(epic.join("STATUS.md"), text).unwrap();
    dir
}

fn check(g: &Path, ticket: &str) -> Option<String> {
    rechazo_de_pedido(g, ticket, Some(ticket), false).map(|r| r.mensaje(ticket))
}

fn gestion_con_tickets(rows: &[(&str, &str, &str)], tickets: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = gestion(rows);
    let dir_tickets = dir.path().join("epic-x").join("tickets");
    std::fs::create_dir_all(&dir_tickets).unwrap();
    for (id, texto) in tickets {
        std::fs::write(dir_tickets.join(format!("{id}.md")), texto).unwrap();
    }
    dir
}

#[test]
fn no_row_asks_to_add_it() {
    let g = gestion(&[("OTRO", "—", "pending")]);
    assert_eq!(
        check(g.path(), "EJ-A").unwrap(),
        "agrega la fila de EJ-A en epic-*/STATUS.md antes de lanzar"
    );
}

#[test]
fn two_rows_require_one() {
    let g = gestion(&[("EJ-B", "—", "pending"), ("EJ-B", "—", "pending")]);
    assert_eq!(
        check(g.path(), "EJ-B").unwrap(),
        "EJ-B tiene 2 filas en epic-*/STATUS.md; lanzar exige una sola"
    );
}

#[test]
fn a_closed_row_refuses_and_a_retry_launches() {
    let g = gestion(&[("EJ-C", "—", "closed 2026-11-23 (merge abc)")]);
    assert!(check(g.path(), "EJ-C")
        .unwrap()
        .contains("está en «closed»; no es lanzable"));
    assert_eq!(
        rechazo_de_pedido(g.path(), "EJ-C", Some("EJ-C"), true),
        None
    );
}

#[test]
fn a_pending_row_launches_and_no_status_skips() {
    let g = gestion(&[("EJ-D", "—", "pending 2026-11-23")]);
    assert_eq!(check(g.path(), "EJ-D"), None);
    let vacia = tempfile::tempdir().unwrap();
    assert_eq!(check(vacia.path(), "EJ-D"), None);
}

#[test]
fn an_open_predecessor_refuses_until_it_closes() {
    let g = gestion(&[
        ("DEP-PRED", "—", "in progress 2026-11-23"),
        ("DEP-HIJO", "depende: DEP-PRED", "pending 2026-11-23"),
    ]);
    assert!(check(g.path(), "DEP-HIJO")
        .unwrap()
        .starts_with("DEP-HIJO no se lanza: predecesor abierto DEP-PRED"));
    let cerrada = gestion(&[
        ("DEP-PRED", "—", "closed 2026-11-23 (merge abc)"),
        ("DEP-HIJO", "depende: DEP-PRED", "pending 2026-11-23"),
    ]);
    assert_eq!(check(cerrada.path(), "DEP-HIJO"), None);
}

#[test]
fn a_cited_owner_exception_admits_an_open_predecessor() {
    for cita in [
        "depende: DEP-PRED [decisión-dueño] M-999 autoriza",
        "depende: DEP-PRED decisiones/pm-ocioso-2026-11-20.md autoriza",
    ] {
        let g = gestion(&[
            ("DEP-PRED", "—", "in progress 2026-11-23"),
            ("DEP-HIJO", cita, "pending 2026-11-23"),
        ]);
        assert_eq!(check(g.path(), "DEP-HIJO"), None, "{cita}");
    }
    assert!(!cites_exception("[decisión-dueño] sin número"));
}

#[test]
fn references_are_not_predecessors_and_a_missing_one_is_named() {
    let g = gestion(&[
        ("FOO", "—", "closed 2026-11-23 (merge abc)"),
        (
            "DEP-HIJO6",
            "depende: M-3002, D-24, FOO",
            "pending 2026-11-23",
        ),
        ("DEP-HIJO7", "depende: BAR", "pending 2026-11-23"),
    ]);
    assert_eq!(check(g.path(), "DEP-HIJO6"), None);
    assert_eq!(
        check(g.path(), "DEP-HIJO7").unwrap(),
        "dependencia inexistente BAR: corrige la fila"
    );
}

/// REVISOR-SIN-DEPENDENCIA: Depende orders the dev launch, never the review
/// of a delivery that already exists. The dev waits; the reviewers launch.
#[test]
fn a_review_request_ignores_its_tickets_depende() {
    let g = gestion(&[
        ("DEP-PRED", "—", "in progress 2026-11-23"),
        ("DEP-REV", "depende: DEP-PRED", "pending 2026-11-23"),
    ]);
    assert!(check(g.path(), "DEP-REV")
        .unwrap()
        .starts_with("DEP-REV no se lanza: predecesor abierto DEP-PRED"));
    assert_eq!(
        check_launch(
            g.path(),
            "REV-DEP-REV--0123456789ab--inverso",
            Some("DEP-REV"),
            false
        ),
        None
    );
}

/// REVISOR-SIN-DEPENDENCIA: a dependency declared only in the ticket file's
/// `**Depende de:**` follows the same rule as the STATUS ones: one that
/// exists nowhere is a typo (`Inexistente`), never an open wait.
#[test]
fn a_declared_missing_dependency_is_inexistent_not_open() {
    let g = gestion_con_tickets(
        &[("EJ-R", "—", "pending 2026-11-23")],
        &[("EJ-R", "# EJ-R\n\n**Depende de:** NOPE\n")],
    );
    assert_eq!(
        check(g.path(), "EJ-R").unwrap(),
        "dependencia inexistente NOPE: corrige la fila"
    );
    let abierta = gestion_con_tickets(
        &[
            ("OTRO", "—", "in progress 2026-11-23"),
            ("EJ-R", "—", "pending 2026-11-23"),
        ],
        &[("EJ-R", "# EJ-R\n\n**Depende de:** OTRO\n")],
    );
    assert!(check(abierta.path(), "EJ-R")
        .unwrap()
        .starts_with("EJ-R no se lanza: predecesor abierto OTRO"));
}

/// GEMELOS-UNO: every header `status alta` reads as a dependency holds the
/// launch too, and an aside after the id names no other one.
#[test]
fn every_declared_dependency_header_holds_the_launch() {
    for campo in [
        "**Depends on:** OTRO",
        "**Deps:** OTRO",
        "Lane **X** · Depends on: OTRO · Decided by: PO",
        "OK dueño. **Depende de:** OTRO (en main, PR #12).",
    ] {
        let g = gestion_con_tickets(
            &[
                ("OTRO", "—", "in progress 2026-11-23"),
                ("EJ-R", "—", "pending 2026-11-23"),
            ],
            &[("EJ-R", &format!("# EJ-R\n\n{campo}\n"))],
        );
        let motivo = check(g.path(), "EJ-R").unwrap_or_default();
        assert!(
            motivo.starts_with("EJ-R no se lanza: predecesor abierto OTRO"),
            "{campo}: {motivo}"
        );
    }
}

#[test]
fn an_archived_predecessor_counts_as_closed() {
    let g = gestion(&[("HIJO-B", "depende: PADRE-A", "pending 2026-11-23")]);
    std::fs::write(
        g.path().join("epic-x").join("STATUS-archivo.md"),
        format!("{HEAD}| PADRE-A | pm/x | — | closed 2026-11-20 | dev | rep | 2026-11-20 |\n"),
    )
    .unwrap();
    assert_eq!(check(g.path(), "HIJO-B"), None);
}

#[test]
fn the_op_reads_the_ticket_from_the_id() {
    let g = gestion(&[("EJ-E", "—", "dropped 2026-11-23")]);
    let error = check_launch(g.path(), "EJ-E--PM-x--1", None, false).unwrap();
    assert!(error.contains("«dropped»"), "{error}");
    assert_eq!(ticket_of("EJ-E--PM-x--1", Some("")), "EJ-E");
}

#[test]
fn sin_fila_senala_alta_con_el_titulo_y_con_fila_no_duplica() {
    let dir = tempfile::tempdir().unwrap();
    let epic = dir.path().join("epic-x");
    std::fs::create_dir_all(epic.join("tickets")).unwrap();
    std::fs::write(
        epic.join("tickets").join("EJ-NUEVO.md"),
        "# EJ-NUEVO · haz algo\n\nclase: bug\n",
    )
    .unwrap();
    std::fs::write(
        epic.join("STATUS.md"),
        format!("{HEAD}| OTRO | pm/x | — | pending 2026-11-23 | dev | rep | 2026-11-23 |\n"),
    )
    .unwrap();
    let falta = falta_fila(dir.path(), "EJ-NUEVO").unwrap();
    assert_eq!(falta["ticket"], "EJ-NUEVO");
    assert_eq!(falta["titulo"], "haz algo");
    let error = check_launch(dir.path(), "EJ-NUEVO--PM-x--1", None, false).unwrap();
    assert!(error.contains("antes de lanzar"), "{error}");
    std::fs::write(
        epic.join("STATUS.md"),
        format!(
            "{HEAD}| OTRO | pm/x | — | pending 2026-11-23 | dev | rep | 2026-11-23 |\n\
             | EJ-NUEVO haz algo | pm/x | — | pending 2026-11-23 | dev | rep | 2026-11-23 |\n"
        ),
    )
    .unwrap();
    assert_eq!(falta_fila(dir.path(), "EJ-NUEVO"), None);
    assert_eq!(
        check_launch(dir.path(), "EJ-NUEVO--PM-x--1", None, false),
        None
    );
}

#[test]
fn semilla_se_rechaza_y_sin_ella_pasa() {
    let g = gestion_con_tickets(
        &[
            ("OTRO", "—", "pending 2026-11-23"),
            ("SEM-A", "depende: OTRO", "pending 2026-11-23"),
        ],
        &[(
            "SEM-A",
            "# SEM-A · algo\n\nclase: bug\n\n**Épica:** epic-x · **PM:** PM-x\nestado: semilla\n",
        )],
    );
    // The seed motive wins over the open predecessor, and `retry` keeps it.
    assert_eq!(
        check(g.path(), "SEM-A").unwrap(),
        "SEM-A es semilla: detalla el ticket y borra `estado: semilla` antes de lanzar"
    );
    assert!(rechazo_de_pedido(g.path(), "SEM-A", Some("SEM-A"), true)
        .unwrap()
        .mensaje("SEM-A")
        .contains("es semilla"));
    // Without the line the same ticket launches (its predecessor is closed).
    let cerrada = gestion_con_tickets(
        &[
            ("OTRO", "—", "closed 2026-11-23 (merge abc)"),
            ("SEM-A", "depende: OTRO", "pending 2026-11-23"),
        ],
        &[("SEM-A", "# SEM-A · algo\n\nclase: bug\n")],
    );
    assert_eq!(check(cerrada.path(), "SEM-A"), None);
}

#[test]
fn segundo_hijo_sin_depende_se_rechaza_y_primero_pasa() {
    let madre = "**Madre:** `epic-x/tickets/MADRE.md`";
    let g = gestion_con_tickets(
        &[
            ("HIJO-A", "—", "pending 2026-11-23"),
            ("HIJO-B", "—", "pending 2026-11-23"),
            ("HIJO-C", "—", "pending 2026-11-23"),
        ],
        &[
            (
                "HIJO-A",
                &format!("# HIJO-A\n\n**Épica:** epic-x · {madre}\n"),
            ),
            (
                "HIJO-B",
                &format!("# HIJO-B\n\n**Épica:** epic-x · {madre}\n"),
            ),
            (
                "HIJO-C",
                &format!("# HIJO-C\n\n**Épica:** epic-x · {madre}\n"),
            ),
        ],
    );
    assert_eq!(check(g.path(), "HIJO-A"), None);
    assert_eq!(
        check(g.path(), "HIJO-B").unwrap(),
        "HIJO-B es hijo 2 de epic-x/tickets/MADRE.md: declara Depende (al menos el hermano anterior)"
    );
    assert_eq!(
        check(g.path(), "HIJO-C").unwrap(),
        "HIJO-C es hijo 3 de epic-x/tickets/MADRE.md: declara Depende (al menos el hermano anterior)"
    );
    // `retry` never skips the sibling order.
    assert!(rechazo_de_pedido(g.path(), "HIJO-B", Some("HIJO-B"), true)
        .unwrap()
        .mensaje("HIJO-B")
        .contains("es hijo 2 de"));
}

#[test]
fn hijo_con_depende_pasa_y_sin_madre_como_hoy() {
    let madre = "**Madre:** `epic-x/tickets/MADRE.md`";
    let g = gestion_con_tickets(
        &[
            ("HIJO-A", "—", "closed 2026-11-23 (merge abc)"),
            ("HIJO-B", "depende: HIJO-A", "pending 2026-11-23"),
            ("SUELTO", "—", "pending 2026-11-23"),
        ],
        &[
            (
                "HIJO-A",
                &format!("# HIJO-A\n\n**Épica:** epic-x · {madre}\n"),
            ),
            (
                "HIJO-B",
                &format!("# HIJO-B\n\n**Épica:** epic-x · {madre}\n"),
            ),
            ("SUELTO", "# SUELTO\n\nclase: bug\n"),
        ],
    );
    assert_eq!(check(g.path(), "HIJO-B"), None);
    assert_eq!(check(g.path(), "SUELTO"), None);
}

#[test]
fn mother_after_the_header_is_ignored_by_the_single_parser() {
    let madre = "**Madre:** `epic-x/tickets/MADRE.md`";
    let g = gestion_con_tickets(
        &[
            ("HIJO-A", "—", "pending 2026-11-23"),
            ("HIJO-B", "—", "pending 2026-11-23"),
        ],
        &[
            (
                "HIJO-A",
                &format!("# HIJO-A\n\n**Épica:** epic-x · {madre}\n"),
            ),
            (
                "HIJO-B",
                &format!("# HIJO-B\n\n**Épica:** epic-x\n\n## Notes\n\n{madre}\n"),
            ),
        ],
    );
    // A body mention is not a declaration: the single header-only parser
    // sees no mother, so there is no sibling order to enforce.
    assert_eq!(
        relay_engine::launch_check::hijos(g.path(), "MADRE"),
        vec!["HIJO-A".to_string()]
    );
    assert_eq!(check(g.path(), "HIJO-A"), None);
    assert_eq!(check(g.path(), "HIJO-B"), None);
}

/// Aprueba `ruta` de `g` con el SHA-256 de su contenido actual, como
/// `relay maqueta aprobar` desde la terminal del dueño.
fn aprobar_maqueta(g: &Path, ruta: &str) {
    let bytes = std::fs::read(g.join(ruta)).unwrap();
    let mut base = relay_log::conectar(&relay_log::ruta_db(g)).unwrap();
    relay_log::maqueta::registrar_aprobacion(
        &mut base,
        ruta,
        &relay_log::maqueta::sha256_hex(&bytes),
        "2026-01-01T00:00:00Z",
        "dueno",
        relay_log::Origen::numerado("maqueta-aprobar"),
    )
    .unwrap();
}

fn gestion_maqueta(campo: &str) -> tempfile::TempDir {
    gestion_con_tickets(
        &[("EJ-MAQ", "—", "pending 2026-11-23")],
        &[(
            "EJ-MAQ",
            &format!("# EJ-MAQ · una pantalla\n\n**Épica:** epic-x · {campo}\n\n## Qué hacer\n\nLa pantalla.\n"),
        )],
    )
}

#[test]
fn maqueta_missing_unapproved_changed_and_approved_gate_the_launch() {
    // Sin cabecera: se lanza igual que hoy, sin maqueta alguna.
    let sin_cabecera = gestion_maqueta("");
    assert_eq!(check(sin_cabecera.path(), "EJ-MAQ"), None);

    let campo = "**Maqueta:** maquetas/ejemplo.html";
    let g = gestion_maqueta(campo);
    let comando = format!(
        "relay maqueta aprobar {} maquetas/ejemplo.html",
        g.path().display()
    );
    // Con cabecera y archivo ausente: no se lanza y el motivo nombra el comando.
    let motivo = check(g.path(), "EJ-MAQ").unwrap();
    assert!(motivo.contains("no existe"), "{motivo}");
    assert!(motivo.contains(&comando), "{motivo}");

    // Archivo presente pero sin aprobar: tampoco.
    std::fs::create_dir_all(g.path().join("maquetas")).unwrap();
    std::fs::write(g.path().join("maquetas/ejemplo.html"), "<html>uno</html>").unwrap();
    let motivo = check(g.path(), "EJ-MAQ").unwrap();
    assert!(motivo.contains("no está aprobada"), "{motivo}");
    assert!(motivo.contains(&comando), "{motivo}");

    // Aprobado y sin cambios: se lanza, y la ruta viaja al encargo del dev.
    aprobar_maqueta(g.path(), "maquetas/ejemplo.html");
    assert_eq!(check(g.path(), "EJ-MAQ"), None);
    assert_eq!(
        relay_engine::launch_check::maqueta_aprobada(g.path(), "EJ-MAQ"),
        Some("maquetas/ejemplo.html".to_string())
    );

    // Editado tras la aprobación: no se lanza, ni con retry.
    std::fs::write(g.path().join("maquetas/ejemplo.html"), "<html>dos</html>").unwrap();
    let motivo = check(g.path(), "EJ-MAQ").unwrap();
    assert!(motivo.contains("cambió desde la aprobación"), "{motivo}");
    assert!(motivo.contains(&comando), "{motivo}");
    let motivo_retry = rechazo_de_pedido(g.path(), "EJ-MAQ", Some("EJ-MAQ"), true)
        .unwrap()
        .mensaje("EJ-MAQ");
    assert!(
        motivo_retry.contains("cambió desde la aprobación"),
        "{motivo_retry}"
    );
}

#[test]
fn maqueta_header_with_a_single_backtick_is_refused() {
    let g = gestion_maqueta("**Maqueta:** maquetas/ejemplo.html `");
    std::fs::create_dir_all(g.path().join("maquetas")).unwrap();
    std::fs::write(g.path().join("maquetas/ejemplo.html"), "<html>uno</html>").unwrap();
    aprobar_maqueta(g.path(), "maquetas/ejemplo.html");
    let motivo = check(g.path(), "EJ-MAQ").unwrap();
    assert!(motivo.contains("ilegible o vacía"), "{motivo}");
    assert!(
        motivo.contains("**Maqueta:** maquetas/<archivo>.html"),
        "{motivo}"
    );
    assert_eq!(
        relay_engine::launch_check::maqueta_aprobada(g.path(), "EJ-MAQ"),
        None
    );
}

#[test]
fn maqueta_header_with_empty_value_is_refused() {
    let g = gestion_maqueta("**Maqueta:**");
    let motivo = check(g.path(), "EJ-MAQ").unwrap();
    assert!(motivo.contains("ilegible o vacía"), "{motivo}");
    assert!(
        motivo.contains("**Maqueta:** maquetas/<archivo>.html"),
        "{motivo}"
    );
    assert_eq!(
        relay_engine::launch_check::maqueta_aprobada(g.path(), "EJ-MAQ"),
        None
    );
}

#[test]
fn maqueta_plain_route_before_a_backticked_field_reads_the_route() {
    let g = gestion_maqueta("**Maqueta:** maquetas/ejemplo.html · **Prioridad:** `alta`");
    std::fs::create_dir_all(g.path().join("maquetas")).unwrap();
    std::fs::write(g.path().join("maquetas/ejemplo.html"), "<html>uno</html>").unwrap();
    aprobar_maqueta(g.path(), "maquetas/ejemplo.html");
    assert_eq!(check(g.path(), "EJ-MAQ"), None);
    assert_eq!(
        relay_engine::launch_check::maqueta_aprobada(g.path(), "EJ-MAQ"),
        Some("maquetas/ejemplo.html".to_string())
    );
}

#[test]
fn maqueta_route_outside_maquetas_is_refused() {
    let g = gestion_maqueta("**Maqueta:** otra/ejemplo.html");
    let motivo = check(g.path(), "EJ-MAQ").unwrap();
    assert!(motivo.contains("fuera de maquetas/"), "{motivo}");
    assert!(motivo.contains("otra/ejemplo.html"), "{motivo}");
    assert_eq!(
        relay_engine::launch_check::maqueta_aprobada(g.path(), "EJ-MAQ"),
        None
    );
}

/// DICE-RESULTADO: the encargo lines come from the epic's `## Resultados`
/// read at call time (synthetic ids/text): two named ids, an escaped `|`,
/// a missing id named «no encontrado», and `None` without the header or
/// without the section.
#[test]
fn resultados_para_prompt_lee_la_epica_en_el_momento() {
    let g = gestion_con_tickets(
        &[("EJ-R", "—", "pending")],
        &[(
            "EJ-R",
            "# EJ-R\n\n**Épica:** epic-x · **Aporta a:** SINT-R1, SINT-R2, SINT-R9\n",
        )],
    );
    let epica = g.path().join("epic-x").join("EPIC.md");
    let tabla = |primera: &str| {
        format!(
            "# Épica sintética\n\n## Resultados\n\n\
             | Id | Resultado | Estado | Evidencia |\n\
             |---|---|---|---|\n\
             | SINT-R1 | {primera} | no cumple | — |\n\
             | SINT-R2 | Segunda condición sintética | no cumple | — |\n"
        )
    };
    std::fs::write(&epica, tabla("Primera condición con informe \\| adjunto")).unwrap();
    let texto = relay_engine::launch_check::resultados_para_prompt(g.path(), "EJ-R")
        .expect("con cabecera y sección hay líneas");
    assert!(
        texto.contains("- SINT-R1: Primera condición con informe | adjunto"),
        "el texto completo, con el `|` escapado de la tabla: {texto}"
    );
    assert!(
        texto.contains("- SINT-R2: Segunda condición sintética"),
        "el segundo id nombrado también viaja: {texto}"
    );
    assert!(
        texto.contains("- SINT-R9: no encontrado"),
        "el id que no existe se nombra sin detener nada: {texto}"
    );
    // The epic changes before launch: the next read carries the new text.
    std::fs::write(&epica, tabla("Primera condición reescrita")).unwrap();
    let texto = relay_engine::launch_check::resultados_para_prompt(g.path(), "EJ-R")
        .expect("sigue habiendo líneas");
    assert!(
        texto.contains("Primera condición reescrita"),
        "se lee en el momento, no de una copia: {texto}"
    );
    // Without the section, or without the header, the encargo is untouched.
    std::fs::write(&epica, "# Épica sintética sin resultados\n").unwrap();
    assert_eq!(
        relay_engine::launch_check::resultados_para_prompt(g.path(), "EJ-R"),
        None
    );
    std::fs::write(&epica, tabla("Primera condición con informe \\| adjunto")).unwrap();
    std::fs::write(
        g.path().join("epic-x/tickets/EJ-R.md"),
        "# EJ-R\n\nsin cabecera de resultados\n",
    )
    .unwrap();
    assert_eq!(
        relay_engine::launch_check::resultados_para_prompt(g.path(), "EJ-R"),
        None
    );
}

/// A `retirado` row named by the ticket travels only as id +
/// retirado + motive + do-not-implement; its literal result text
/// never does, while a vigente row still travels literally.
#[test]
fn resultados_para_prompt_nombra_el_retirado_sin_traer_su_texto() {
    let g = gestion_con_tickets(
        &[("EJ-R", "—", "pending")],
        &[(
            "EJ-R",
            "# EJ-R\n\n**Épica:** epic-x · **Aporta a:** SINT-R1, SINT-R2\n",
        )],
    );
    let epica = g.path().join("epic-x").join("EPIC.md");
    std::fs::write(
        &epica,
        "# Épica sintética\n\n## Resultados\n\n\
         | Id | Resultado | Estado | Evidencia |\n\
         |---|---|---|---|\n\
         | SINT-R1 | Texto vigente que sí viaja literal | no cumple | — |\n\
         | SINT-R2 | Texto retirado que no debe viajar | retirado | motivo sintético del descarte |\n",
    )
    .unwrap();
    let texto = relay_engine::launch_check::resultados_para_prompt(g.path(), "EJ-R")
        .expect("con cabecera y sección hay líneas");
    assert!(
        texto.contains("- SINT-R1: Texto vigente que sí viaja literal"),
        "el vigente viaja literal: {texto}"
    );
    assert!(texto.contains("SINT-R2"), "nombra el id retirado: {texto}");
    assert!(
        texto.contains("retirado"),
        "dice que está retirado: {texto}"
    );
    assert!(
        texto.contains("motivo sintético del descarte"),
        "trae el motivo: {texto}"
    );
    assert!(
        texto.contains("no lo implementes"),
        "dice que no lo implemente: {texto}"
    );
    assert!(
        !texto.contains("Texto retirado que no debe viajar"),
        "el texto del resultado retirado no viaja: {texto}"
    );
}
