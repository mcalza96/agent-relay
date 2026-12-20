#![allow(clippy::expect_used)]
//! Board regression locks (RUST-70-STATUS): snapshots captured from the
//! Python output in `/tmp/cap70/python` before deleting `board/status.py`
//! et al, plus a one-line row-edit lock. The fixture mirrors
//! `/tmp/cap70/fixture.py` (header + 11 rows) so the `RUST-70-J` flag lands
//! on line 14 exactly like the Python `revisar` capture.

use std::path::{Path, PathBuf};

use relay_board::{escribir, filas, focus, mando, partes};

const CABECERA: &str = "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n";

const FILAS: [&str; 11] = [
    "| RUST-70-A Alta ejemplo | PM-ui | — | pending 2026-01-01 | — | epic-ejemplo/tickets/RUST-70-A.md | 2026-01-01 10:00 +0000 |",
    "| RUST-70-B Tubo \\\\| escapado | PM-ui | — | pending 2026-01-02 | — | epic-ejemplo/tickets/RUST-70-B.md | 2026-01-02 10:00 +0000 |",
    "| RUST-70-C En pausa | PM-ui | — | deferred 2026-02-01 (pausa) | — | epic-ejemplo/tickets/RUST-70-C.md | 2026-02-01 10:00 +0000 |",
    "| RUST-70-D Caido | PM-ui | — | dropped 2026-02-02 (motivo) | — | epic-ejemplo/tickets/RUST-70-D.md | 2026-02-02 10:00 +0000 |",
    "| RUST-70-E Devuelto | PM-ui | — | returned 2026-01-10 | — | epic-ejemplo/tickets/RUST-70-E.md | 2026-01-10 10:00 +0000 |",
    "| RUST-70-F En marcha | PM-ui | RUST-70-A | in progress (auto: pedido vivo) 2026-03-01 | — | epic-ejemplo/tickets/RUST-70-F.md | 2026-03-01 10:00 +0000 |",
    "| RUST-70-G Con PR | PM-ui | — | reported (auto: PR registrada) 2026-03-02 | — | epic-ejemplo/tickets/RUST-70-G.md | 2026-03-02 10:00 +0000 |",
    "| RUST-70-H Cierre | PM-ui | — | pending 2026-01-03 | — | epic-ejemplo/tickets/RUST-70-H.md | 2026-01-03 10:00 +0000 |",
    "| RUST-70-I Cerrado | PM-ui | — | pending 2026-05-01 | — | epic-ejemplo/tickets/RUST-70-I.md | 2026-05-01 10:00 +0000 |",
    "| RUST-70-J Raro | PM-ui | — | en orbita | — | epic-ejemplo/tickets/RUST-70-J.md | 2026-01-04 10:00 +0000 |",
    "| RUST-70-K Corta |",
];

fn gestion() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let epica = tmp.path().join("epic-ejemplo");
    std::fs::create_dir_all(epica.join("tickets")).expect("tickets");
    let texto = format!(
        "# STATUS · epic-ejemplo\n\n{CABECERA}{}\n",
        FILAS.join("\n")
    );
    std::fs::write(epica.join("STATUS.md"), texto).expect("STATUS.md");
    let g = tmp.path().to_path_buf();
    (tmp, g)
}

fn normaliza(gestion: &Path, lineas: &[String]) -> String {
    let base = gestion.display().to_string();
    lineas
        .iter()
        .map(|l| l.replace(&base, "G").replace('\\', "/"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `revisar` flags the off-flow row on line 14, like the Python capture.
#[test]
fn revisar_marca_la_fila_fuera_de_flujo() {
    let (_tmp, g) = gestion();
    let flags = filas::revisar(&g);
    assert_eq!(flags.len(), 1);
    insta::assert_snapshot!(normaliza(&g, &flags), @"G/epic-ejemplo/STATUS.md:14: RUST-70-J Raro: la fila dice «en orbita», fuera del flujo (usa uno de: in progress, reported, deferred, returned, pending, dropped, closed)");
}

/// `partes` reads the `## Partes` list and table, like the Python capture.
#[test]
fn partes_lee_lista_y_tabla() {
    let (_tmp, g) = gestion();
    let h = g.join("epic-ejemplo").join("tickets").join("RUST-70-H.md");
    std::fs::write(
        &h,
        "# RUST-70-H Cierre\n\n## Partes\n\n- primera\n- segunda depende de RUST-70-A\n",
    )
    .expect("H");
    let f = g.join("epic-ejemplo").join("tickets").join("RUST-70-F.md");
    std::fs::write(
        &f,
        "# RUST-70-F En marcha\n\n## Partes\n\n| Parte | Deps |\n|---|---|\n| alfa | RUST-70-A |\n",
    )
    .expect("F");
    std::fs::write(
        g.join("epic-ejemplo").join("tickets").join("RUST-70-A.md"),
        "# RUST-70-A\n",
    )
    .expect("A");
    let py = |v: Vec<(String, Vec<String>)>| {
        let filas = v
            .iter()
            .map(|(p, ds)| {
                let deps = ds
                    .iter()
                    .map(|d| format!("'{d}'"))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("('{p}', [{deps}])")
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("[{filas}]")
    };
    insta::assert_snapshot!(py(partes::partes(&g, "RUST-70-H")), @"[('primera', []), ('segunda', ['RUST-70-A'])]");
    insta::assert_snapshot!(py(partes::partes(&g, "RUST-70-F")), @"[('Parte', []), ('alfa', ['RUST-70-A'])]");
    insta::assert_snapshot!(py(partes::partes(&g, "RUST-70-A")), @"[]");
}

/// `check_texto` flags the executed directive still in the anchor.
#[test]
fn foco_marca_directiva_ejecutada() {
    let texto = "# Linea ui\n\n**Level:** line\n**State:** active\n**PM:** PM-ui\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-2 | objective | ui | Mandato de la linea | 2026-01-02 | — | in force |\n| D-3 | decision | ui | Vieja | 2026-01-03 | — | executed (rep.md) |\n";
    let flags = focus::check_texto("lines/ui.md", texto);
    insta::assert_snapshot!(flags.join("\n"), @"lines/ui.md: line 10: D-3 is executed: move it to ## Archived");
}

/// Row edit in one line: `deferred` → `dropped` rewrites State + Updated.
#[test]
fn marcar_reescribe_estado_y_fecha_en_una_linea() {
    let (_tmp, g) = gestion();
    let ruta = g.join("epic-ejemplo").join("STATUS.md");
    mando::validar_marcar("RUST-70-C", "dropped", "se cierra").expect("receta");
    let texto = mando::texto_decision(
        "dropped",
        "se cierra",
        "2026-12-09",
        "deferred 2026-02-01 (pausa)",
    )
    .expect("celda");
    escribir::escribir_celda(&ruta, "RUST-70-C", &texto, "2026-12-09 10:00 +0000")
        .expect("escribe");
    let fila = std::fs::read_to_string(&ruta)
        .expect("lee")
        .lines()
        .find(|l| l.contains("RUST-70-C "))
        .expect("fila")
        .to_string();
    insta::assert_snapshot!(fila, @"| RUST-70-C En pausa | PM-ui | — | dropped 2026-12-09 (se cierra) | — | epic-ejemplo/tickets/RUST-70-C.md | 2026-12-09 10:00 +0000 |");
}
