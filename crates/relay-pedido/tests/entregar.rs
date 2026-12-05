//! RUST-60: delivery rules, scripted git, temp gestion.

use relay_git::arbol::FalsoGit;
use relay_pedido::entregar::{files_vs_decisiones, limpio, nombrados, reglas, reporte_cita, seccion, Entrega};
use std::path::Path;

const SHA: &str = "abcdef1234567890abcdef1234567890abcdef12";

fn gestion_con_ticket(reporte: Option<&str>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tmp");
    let epica = dir.path().join("epic-x");
    std::fs::create_dir_all(epica.join("tickets")).expect("tickets");
    std::fs::write(epica.join("tickets/T-1.md"), "# T-1\n\n## Files\n\n- `src/a.py`\n").expect("ticket");
    if let Some(texto) = reporte {
        std::fs::create_dir_all(epica.join("reports")).expect("reports");
        std::fs::write(epica.join("reports/T-1.md"), texto).expect("reporte");
    }
    dir
}

fn entrega<'a>(gestion: &'a Path, declarados: &[&str]) -> Entrega<'a> {
    Entrega {
        project: Path::new("/repo"),
        directory: Path::new("/repo/wt"),
        gestion,
        base: "base",
        sha: SHA,
        ticket: Some("T-1"),
        declarados: declarados.iter().map(|s| (*s).to_string()).collect(),
    }
}

#[test]
fn worktree_sucio_lista_los_archivos() {
    let git = FalsoGit::default().con("status --porcelain --untracked-files=all", Ok("?? x.txt\n M src/a.py"));
    let error = limpio(&git, Path::new("/repo/wt")).expect_err("sucio");
    assert!(error.ends_with("x.txt, src/a.py"), "{error}");
}

#[test]
fn reporte_sin_sha_o_sin_decisiones_rechaza() {
    let g = gestion_con_ticket(Some("SHA abcdef12\n"));
    assert!(reporte_cita(&entrega(g.path(), &[])).expect_err("sin sección").contains("## Decisiones fuera del ticket"));
    let g = gestion_con_ticket(Some("## Decisiones fuera del ticket\nNinguna\n"));
    assert!(reporte_cita(&entrega(g.path(), &[])).expect_err("sin sha").contains("no cita el SHA entregado abcdef12"));
    let g = gestion_con_ticket(None);
    assert!(reporte_cita(&entrega(g.path(), &[])).expect_err("sin reporte").contains("falta el reporte"));
    let g = gestion_con_ticket(Some("abcdef12\n## Decisiones fuera del ticket\nNinguna\n"));
    assert_eq!(reporte_cita(&entrega(g.path(), &[])), Ok(()));
}

#[test]
fn fuera_de_files_pasa_solo_lo_nombrado() {
    let g = gestion_con_ticket(Some("abcdef12\n## Decisiones fuera del ticket\nToqué `src/b.py` y docs/c.md por la ruta.\n## Otra\n"));
    let e = entrega(g.path(), &["src/a.py"]);
    let cambiados: Vec<String> = ["src/a.py", "src/b.py", "docs/c.md", "src/d.py"].iter().map(|s| (*s).to_string()).collect();
    assert_eq!(
        files_vs_decisiones(&e, &cambiados),
        Err("el diff trae rutas fuera de Files sin nombrar en `## Decisiones fuera del ticket`: src/d.py".to_string())
    );
    assert_eq!(files_vs_decisiones(&entrega(g.path(), &[]), &cambiados), Ok(()));
}

#[test]
fn todas_las_reglas_a_la_vez() {
    let g = gestion_con_ticket(None);
    let git = FalsoGit::default()
        .con("status --porcelain --untracked-files=all", Ok("?? x.txt"))
        .con(&format!("diff --name-only origin/main...{SHA}"), Ok("src/a.py\nsrc/z.py"));
    let errores = reglas(&git, &entrega(g.path(), &["src/a.py"]));
    assert_eq!(errores.len(), 3, "{errores:?}");
}

#[test]
fn seccion_y_nombrados_como_python() {
    assert_eq!(seccion("## A\nuno\n  dos\n##B no corta\n## C\n", "A").as_deref(), Some("uno dos ##B no corta"));
    assert_eq!(seccion("## Ax\n", "A"), None);
    assert_eq!(nombrados("ver `a b.py`, x/y; /z y w/ `` k/l:"), vec!["a b.py", "x/y", "k/l"]);
}
