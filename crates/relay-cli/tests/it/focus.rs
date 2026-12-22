//! FOCO-SIN-LINEAS: the focus stays at two levels, project and epic; the
//! legacy `focus/lines/` is ignored with one warning and never checked.

#![allow(clippy::unwrap_used, clippy::expect_used)]
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static CONTADOR: AtomicU64 = AtomicU64::new(0);

const PROJECT: &str = "# Focus of project DEMO\n\n**Level:** project\n**State:** active\n\n## Objective\n\n> probar el ancla\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | objective | project | probar el ancla | 2026-12-09 | — | in force |\n";
const EPIC: &str = "# Focus of epic ui\n\n**Level:** epic\n**State:** active\n\n## Objective\n\n> mandar la epica ui\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-10 | objective | epic | mandar la epica ui | 2026-12-09 | — | in force |\n";
/// A line file that would flag if anyone still read it: bad state and an
/// executed directive left in the anchor.
const LINEA: &str = "# Focus of line ui\n\n**Level:** line\n**State:** roto\n**PM:** PM-ui\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-7 | objective | line | mandar la linea ui | 2026-12-09 | — | executed (rep.md) |\n";

fn gestion() -> PathBuf {
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("relay-focus-{n}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(dir.join("focus").join("lines")).unwrap();
    std::fs::create_dir_all(dir.join("epic-ui")).unwrap();
    std::fs::write(
        dir.join(".agent-relay").join("local.toml"),
        format!("gestion = '{}'\n", dir.display()),
    )
    .unwrap();
    std::fs::write(dir.join("focus").join("PROJECT.md"), PROJECT).unwrap();
    std::fs::write(dir.join("epic-ui").join("EPIC.md"), EPIC).unwrap();
    std::fs::write(dir.join("focus").join("lines").join("ui.md"), LINEA).unwrap();
    dir
}

/// Turn identity vars every `relay` call in these tests clears.
const ENV_TURNO: [&str; 6] = [
    "AGENT_RELAY_BUZON",
    "PM_LINE",
    "AGENT_RELAY_GESTION",
    "GESTION",
    "AGENT_RELAY_TEST_REPO",
    "AGENT_RELAY_TEST_GESTION_DIR",
];

fn salida(cmd: &mut std::process::Command) -> (i32, String, String) {
    let salida = cmd.output().unwrap();
    (
        salida.status.code().unwrap_or(1),
        String::from_utf8_lossy(&salida.stdout).into_owned(),
        String::from_utf8_lossy(&salida.stderr).into_owned(),
    )
}

/// `relay <args> <dir>` with the turn identity cleared.
fn relay(args: &[&str], dir: &Path) -> (i32, String, String) {
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.args(args).arg(dir);
    for var in ENV_TURNO {
        cmd.env_remove(var);
    }
    salida(&mut cmd)
}

/// `relay <args>` with `dir` as the working directory (a bare `focus` path
/// needs a cwd) and the turn identity cleared.
fn relay_en(args: &[&str], dir: &Path) -> (i32, String, String) {
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.args(args).current_dir(dir);
    for var in ENV_TURNO {
        cmd.env_remove(var);
    }
    salida(&mut cmd)
}

fn cuenta(texto: &str, patrón: &str) -> usize {
    texto.matches(patrón).count()
}

#[test]
fn anchor_sin_linea_imprime_proyecto_y_epica() {
    let dir = gestion();
    let (rc, texto, _) = relay(&["focus", "anchor"], &dir.join("epic-ui"));
    assert_eq!(rc, 0);
    assert!(
        texto.contains(&format!(
            "<!-- {} -->",
            dir.join("focus").join("PROJECT.md").display()
        )),
        "trae el proyecto:\n{texto}"
    );
    assert!(texto.contains("probar el ancla"), "palabras del proyecto");
    assert!(
        texto.contains(&format!(
            "<!-- {} -->",
            dir.join("epic-ui").join("EPIC.md").display()
        )),
        "trae la épica:\n{texto}"
    );
    assert!(texto.contains("mandar la epica ui"), "palabras de la épica");
    assert_eq!(
        cuenta(&texto, "[focus]"),
        1,
        "un aviso único por focus/lines/:\n{texto}"
    );
    assert!(
        texto.contains("focus/lines") && texto.contains("is ignored"),
        "el aviso nombra focus/lines/:\n{texto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_no_menciona_lineas_y_las_ignora() {
    let dir = gestion();
    let (rc, texto, _) = relay(&["focus", "check"], &dir);
    assert_eq!(rc, 0, "nada que marcar fuera de líneas:\n{texto}");
    assert!(
        !texto.contains("lines/ui.md") && !texto.contains("level 'line'"),
        "no menciona el nivel de línea:\n{texto}"
    );
    assert!(
        !texto.contains("D-7") && !texto.contains("state \"roto\""),
        "no revisa el archivo de línea:\n{texto}"
    );
    assert_eq!(
        cuenta(&texto, "[focus]"),
        1,
        "un aviso único por focus/lines/:\n{texto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn la_plantilla_de_focus_pasa_el_check() {
    let plantilla = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/FOCUS.md");
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.arg("focus").arg("check").arg(&plantilla);
    let salida = cmd.output().unwrap();
    let texto = String::from_utf8_lossy(&salida.stdout);
    assert_eq!(
        salida.status.code(),
        Some(0),
        "la plantilla pasa focus check:\n{texto}"
    );
    assert!(texto.trim().is_empty(), "sin banderas:\n{texto}");
}

#[test]
fn stale_days_es_error_de_uso() {
    let dir = gestion();
    let (rc, texto, error) = relay(&["focus", "check", "--stale-days", "30"], &dir);
    assert_eq!(rc, 2, "--stale-days ya no existe");
    assert!(!texto.contains("30"), "no toma 30 como archivo:\n{texto}");
    assert!(
        error.contains("--stale-days"),
        "el error nombra el flag:\n{error}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn el_flag_line_ya_no_existe() {
    let dir = gestion();
    let (rc, _, _) = relay(&["focus", "anchor", "--line", "ui"], &dir);
    assert_eq!(rc, 2, "--line es error de uso");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn claim_no_pide_by_y_cuenta_las_epicas() {
    let dir = gestion();
    let (rc, texto, _) = relay(&["focus", "claim", "D", "--repo"], &dir);
    assert_eq!(rc, 0);
    assert_eq!(texto.trim(), "D-11", "D-1 y D-10 tomados, sigue D-11");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn archivar_trabaja_sobre_la_epica() {
    let dir = gestion();
    let ejecutada = format!(
        "{EPIC}| D-11 | decision | epic | ya hecha | 2026-12-10 | — | executed (rep.md) |\n"
    );
    std::fs::write(dir.join("epic-ui").join("EPIC.md"), ejecutada).unwrap();
    for ruta in [&dir, &dir.join("epic-ui")] {
        let (rc, texto, _) = relay(&["focus", "archivar", "--dry-run"], ruta);
        assert_eq!(rc, 0);
        assert!(
            texto.contains("EPIC.md: 1 directivas a ## Archived"),
            "archiva la fila ejecutada de la épica desde {}:\n{texto}",
            ruta.display()
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_de_focus_relativo_ilega_a_las_epicas() {
    let dir = gestion();
    // A flag inside the epic: only visible when the gestion of `focus` is `.`.
    let epica = format!(
        "{EPIC}| D-11 | decision | epic | ya hecha | 2026-12-10 | — | executed (rep.md) |\n"
    );
    std::fs::write(dir.join("epic-ui").join("EPIC.md"), epica).unwrap();
    let (rc, texto, _) = relay_en(&["focus", "check", "focus/"], &dir);
    assert_eq!(rc, 0, "el foco relativo se revisa:\n{texto}");
    assert!(
        texto.contains("D-11 is executed"),
        "la épica entra aunque el foco venga relativo:\n{texto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_de_un_archivo_de_lineas_solo_avisa() {
    let dir = gestion();
    let linea = dir.join("focus").join("lines").join("ui.md");
    let (rc, texto, _) = relay(&["focus", "check"], &linea);
    assert_eq!(rc, 0);
    assert_eq!(cuenta(&texto, "[focus]"), 1, "solo el aviso:\n{texto}");
    assert!(
        !texto.contains("FLAG"),
        "no lintea el archivo de línea:\n{texto}"
    );
    assert!(
        !texto.contains("D-7")
            && !texto.contains("level 'line'")
            && !texto.contains("state \"roto\""),
        "no menciona su contenido:\n{texto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn claim_rechaza_by_retirado() {
    let dir = gestion();
    let (rc, texto, error) = relay_en(&["focus", "claim", "--by", "PM-x"], &dir);
    assert_eq!(rc, 2, "--by ya no existe");
    assert!(texto.trim().is_empty(), "no imprime un id:\n{texto}");
    assert!(error.contains("--by"), "el error lo nombra:\n{error}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn archivar_no_toma_el_valor_de_epic_como_path() {
    let dir = gestion();
    let ejecutada = format!(
        "{EPIC}| D-11 | decision | epic | ya hecha | 2026-12-10 | — | executed (rep.md) |\n"
    );
    std::fs::write(dir.join("epic-ui").join("EPIC.md"), &ejecutada).unwrap();
    // Without PATH, the value of --epic is not a path.
    let (rc, texto, error) = relay_en(&["focus", "archivar", "--epic", "epic-ui"], &dir);
    assert_eq!(rc, 2, "sin PATH es error de uso:\n{texto}{error}");
    assert!(!texto.contains("## Archived"), "no archiva nada:\n{texto}");
    // With PATH, --epic names the epic instead of adding a positional.
    let (rc, texto, _) = relay_en(
        &["focus", "archivar", "--dry-run", "--epic", "epic-ui", "."],
        &dir,
    );
    assert_eq!(rc, 0);
    assert!(
        texto.contains("EPIC.md: 1 directivas a ## Archived"),
        "archiva la épica nombrada:\n{texto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
